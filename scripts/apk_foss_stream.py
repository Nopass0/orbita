"""Offline, foreground-only Phone path for the original pinned APK."""
import re
import struct
import time

import apk_foss_release as retail
import apk_foss_review as review
import arm_fixture
import check_android_native as x86

require = arm_fixture.require
MARK = "APK stream "
ENTERED = "Ok(Some(ApplicationEntered { providers: 4, method: 9446, pending: 12856 }))"
ACTIONS = ("Install", "Open", "Open", "Remove")


def installed_totals(arm):
    """Installed open runs the signed Application and verified provider chain."""
    return (108724 if arm else 81393, 3396, 5274)


def receipt(apk, cert, package):
    """Compare the full owner, signed identity and source, including both digests."""
    return (b"ORBREF\2" + struct.pack("<I", 1000) + package.encode() + b"\0"
            + struct.pack("<QQB", 49279, apk[1], 6)
            + bytes.fromhex(cert) + bytes.fromhex(apk[2]) + review.SOURCE.encode())


def trace(text, arm, totals, count):
    boot = "Orbita Phone ARM64 EL1" if arm else "UEFI entry reached"
    require(text.count(boot) == 1 and 0 <= count <= len(ACTIONS), "unexpected reset or action")
    for item in ("APK prologue ", "PANIC:", "Exception Type", "panicked at", "ARM64 panic",
                 "ARM64 fault", "disk error", "flushed=false", "android offloaded to AP worker"):
        require(item not in text, "guest error, terminal invocation or snapshot dispatch")
    ready, times, pids, pending = not arm, [], set(), False
    for line in text.splitlines():
        if line == arm_fixture.READY:
            require(arm and not ready, "duplicate or foreign EL0 boot")
            ready = True
            continue
        if "ARM64 APK " in line or x86.PREFIX in line:
            require(ready and not pending and len(times) in (1, 2),
                    "process outside the two confirmed openings")
            if arm:
                event = arm_fixture.EVENT.fullmatch(line)
                require(event, "malformed EL0 event")
                observed = tuple(map(int, event.groups()))
            else:
                require(x86.PREFIX in line, "foreign process")
                event = x86.ENTRY.fullmatch(line[line.index(x86.PREFIX):].rstrip())
                require(event, "malformed ring 3 event")
                observed = tuple(map(int, event.groups()[1:4]))
                pid = int(event[1])
                require(0 < pid < 2**32 and pid not in pids, "reused process")
                pids.add(pid)
            require(observed == totals,
                    f"APK code bytes, calls, steps: observed {observed}, expected {totals}")
            pending = True
        elif MARK in line:
            match = re.fullmatch(r"APK stream (Install|Open|Remove) elapsed_ms=Some\(([0-9]{1,10})\) result=(.+)",
                                 line[line.index(MARK):].rstrip())
            require(match and len(times) < count and match[1] == ACTIONS[len(times)],
                    "unexpected, repeated or incomplete card action")
            opening = match[1] == "Open"
            require(pending == opening and match[3] == (ENTERED if opening else "Ok(None)"),
                    "missing native event or unexpected stop")
            times.append(int(match[2]))
            pending = False
    require(ready and len(times) == count and not pending, "incomplete confirmation sequence")
    return times


def scan_report(text, *, arm, cpus, size, strict=False):
    """Validate all scan markers, including their position before the first action."""
    rows, admissions, action = [], {}, False
    for line in text.splitlines():
        action |= MARK in line
        if "APK split " in line:
            marker = re.fullmatch(r"APK split primary=([1-7]) status=(single|source|idle|queued|occupied|full)",
                                  line[line.index("APK split "):].rstrip())
            require(marker and not action and not arm and rows and len(rows) not in admissions,
                    "invalid or repeated APK helper admission")
            admissions[len(rows)] = (int(marker[1]), marker[2])
        if "APK v2 " in line:
            require(not action and not arm and line.count("APK v2 ") == 1,
                    "unexpected scan after confirmation or on another platform")
            rows.append(line[line.index("APK v2 "):].rstrip())
    if not rows:
        require(not strict, "missing guest scan measurements")
        return None
    begin = re.fullmatch(r"APK v2 start ms=Some\(([0-9]{1,20})\) workers=([0-7])", rows[0])
    end = re.fullmatch(r"APK v2 finish ms=Some\(([0-9]{1,20})\) size=([0-9]{1,10}) accepted=true", rows[-1])
    require(begin and end and int(end[2]) == size, "incomplete scan or wrong source")
    start, online = map(int, begin.groups())
    finish = int(end[1])
    require(start <= finish < 2**64 and 0 <= online < cpus <= 4, "invalid scan clocks or CPU count")
    workers, turns, paired, routes = set(), 0, {}, []
    pages = (size + 65535) // 65536
    for index, row in enumerate(rows[1:-1]):
        digest = re.fullmatch(r"APK v2 digest worker=([1-7]) page=65536 turns=([1-9][0-9]{0,4})", row)
        if digest:
            # A split is only offered on the very first turn of an
            # immutable source. The two APs report their actual cursors.
            require(index == 1 and online >= 3 and int(digest[1]) == online - 2
                    and size > 8 * 1024**2 and 0 < turns <= pages + 4 and int(digest[2]) <= pages,
                    "unexpected whole-file worker or repeated resident check")
            workers.add(int(digest[1]))
            paired = {"content_turns": turns, "digest_worker": int(digest[1]), "digest_turns": int(digest[2])}
            continue
        record = re.fullmatch(r"APK v2 scan worker=([1-7]) page=65536 turns=([1-9][0-9]{0,4})", row)
        require(record and int(record[1]) == online - 1, "scan on presentation CPU or invalid turn count")
        if admissions:
            marker = admissions.get(index + 1)
            require(marker and marker[0] == int(record[1]), "missing or mismatched APK helper admission")
            route = marker[1]
            require((route == "single") == (online < 3 or size <= 8 * 1024**2)
                    and (route in ("idle", "queued")) == rows[index + 2].startswith("APK v2 digest "),
                    "APK helper admission disagrees with worker results")
            routes.append(route)
        workers.add(int(record[1]))
        turns += int(record[2])
    require(len(routes) == len(admissions), "unmatched APK helper admission")
    if routes:
        paired["helper_admission"] = routes
    # Resident data can need extra turns to finish signed section boundaries.
    # A full queue may leave one cursor behind. The serial worker
    # resumes both, taking at most the longer of the two remaining jobs.
    content = paired.get("content_turns", 0)
    remaining = max(pages + 4 - content, pages - paired.get("digest_turns", 0))
    require(turns - content <= remaining, "repeated scan of the same APK")
    if strict:
        require(online == cpus - 1 and bool(workers) == (cpus >= 3),
                "missing online CPU or unexpected verification path")
    return {"elapsed_ms": finish - start, "online_workers": online,
            "scan_workers": sorted(workers), "worker_turns": turns, "page_bytes": 65536, **paired}


def require_parallel_hashes(scan, size):
    """Require a full two-worker pass for the exact pinned six-DEX fixture."""
    pages = (size + 65535) // 65536
    require(scan and scan["online_workers"] == 3 and scan["scan_workers"] == [1, 2]
            and scan.get("digest_worker") == 1 and scan.get("digest_turns") == pages
            and scan.get("content_turns") == scan["worker_turns"] == pages + 3,
            "missing complete parallel SHA-256 and APK v2 verification")


def input_report(text, *, size, strict=False):
    """Counters for this exact signed fixture, with no dependency on its UI timings."""
    rows, action = [], False
    for line in text.splitlines():
        action |= MARK in line
        if "APK input " in line:
            require(not action and line.count("APK input ") == 1, "late or ambiguous source measurement")
            rows.append(line[line.index("APK input "):].rstrip())
    if not rows:
        require(not strict, "missing APK input measurements")
        return None
    require(len(rows) == 3, "incomplete or repeated source measurements")
    lookup = re.fullmatch(r"APK input lookup start=Some\(([0-9]{1,20})\) end=Some\(([0-9]{1,20})\) "
                          r"size=([0-9]{1,10})", rows[0])
    checked = re.fullmatch(r"APK input verified ms=Some\(([0-9]{1,20})\)", rows[1])
    link = re.fullmatch(r"APK input linked source_calls=([0-9]{1,10}) source_bytes=([0-9]{1,10}) "
                        r"page_calls=([0-9]{1,10}) page_bytes=([0-9]{1,10}) selected=([0-9]{1,10})", rows[2])
    require(lookup and checked and link and int(lookup[3]) == size, "malformed measurements or wrong APK")
    start, end, final = int(lookup[1]), int(lookup[2]), int(checked[1])
    require(start <= end <= final < 2**64, "APK verification clock moved backwards")
    calls, total, pages, copied, selected = map(int, link.groups())
    # Initial source calls only exist on a deferred file. The resident
    # mirror and the deferred variant both hash the full original APK.
    require((calls, total) in ((0, 0), (11207, size + 1335129)), "invalid deferred source count")
    # Exactly 12 pages of directory, one of manifest, 303 DEX pages
    # and one final live check. The last page is short on both reads.
    require((pages, copied, selected) == (317, 20681332, 19495101), "unexpected DEX read amplification")
    return {"backing": "ranges" if calls else "resident", "metadata_ms": end - start,
            "verify_ms": final - end, "review_ms": final - start,
            "source_calls": calls, "source_bytes": total, "dex_page_calls": pages,
            "dex_page_bytes": copied, "zip_payload_bytes": selected}


def wait_action(phone, arm, totals, count):
    # Linking six signed DEX members may outlast a normal frame deadline.
    limit = time.monotonic() + (1200 if count == 1 else 150)
    while time.monotonic() < limit:
        text = phone.log.read_text(errors="replace")
        if text.count(MARK) >= count or any(m in text for m in ("PANIC:", "ARM64 panic", "ARM64 fault")):
            return trace(text, arm, totals, count)
        time.sleep(0.35)
    raise TimeoutError("missing foreground " + ACTIONS[count - 1])


def same_open_button(first, again):
    """Hover changes the blue fill. Match the actual bright glyph pixels."""
    if len(first) != 480 * 1040 * 3 or len(again) != len(first):
        return False

    def label(frame):
        pixels = 0
        ink = set()
        for y in range(927, 960):
            for x in range(244, 445):
                at = 3 * (480 * y + x)
                red, green, blue = frame[at:at + 3]
                if blue >= 155 and blue - red >= 75:
                    pixels += 1
                elif red >= 215:
                    ink.add(at)
        return ink if pixels >= 5800 and len(ink) >= 60 else None

    ink = label(first)
    return ink is not None and ink == label(again)


def exercise(phone, read, android, apk, cert, package, totals, *, arm, cpus=2, check_scan=False,
             check_input=False, check_parallel_hashes=False, release_card=False):
    require(not release_card or not (check_scan or check_input or check_parallel_hashes),
            "release cards have no diagnostic counters")
    visual = retail.Observations(arm, totals) if release_card else None
    name = "/home/user/Android/" + package
    ref, copy = name + ".ref", name + ".apk"
    expected = receipt(apk, cert, package)
    delta, tap = android["fraction"], android["tap"]
    sheet, card = android["SHEET"], android["CARD"]
    _, index, checked = review.inspect_card(phone, android, split=True)
    require(read(ref) is None and read(copy) is None, "unexpected publication before confirmation")
    text = phone.log.read_text(errors="replace")
    if visual:
        visual.check(phone, 0)
    else:
        trace(text, arm, totals, 0)
        scan = scan_report(text, arm=arm, cpus=cpus, size=apk[1], strict=check_scan)
        if check_parallel_hashes:
            require_parallel_hashes(scan, apk[1])
    start = time.monotonic_ns()
    phone.tap(336, 944)
    if not visual:
        wait_action(phone, arm, totals, 1)
    installed = phone.frame("linked", lambda f: delta(checked, f, sheet, 35) > 0.022
                            and review.verified_rows(f)
                            and (not visual or retail.matches(f, retail.INSTALLED)), timeout=80)
    if visual:
        visual.observed(phone, start)
    review.check_rows(installed)
    require(review.saved(read, ref) == expected and read(copy) is None, "wrong registration or duplicated APK")
    for attempt in range(2):
        time.sleep(0.7)
        start = time.monotonic_ns()
        phone.tap(340, 944)
        if not visual:
            wait_action(phone, arm, totals, 2 + attempt)
        stopped = phone.frame("providers-" + str(attempt + 1),
                              lambda f: delta(installed, f, card, 35) > 0.025
                              and android["contrast"](f, (26, 265, 235, 287), 45) > 140
                              and (not visual or retail.completed(f)))
        if visual:
            visual.observed(phone, start)
        require(read(ref) == expected and read(copy) is None, "opening changed the registration")
        time.sleep(0.7)
        if attempt == 0:
            tap(phone, *review.BACK, 2)
            phone.frame("linked-catalog", lambda f: delta(stopped, f, card) > 0.07)
            tap(phone, 155, 194, 2)
            restored = phone.frame("reopened", lambda f: same_open_button(installed, f)
                                   and delta(installed, f, (40, 884, 214, 978), 35) < 0.012
                                   and delta(installed, f, card) < 0.015 and review.verified_rows(f))
            review.check_rows(restored)
            if visual:
                require(retail.matches(restored, retail.INSTALLED), "stale stop after reopening")
                visual.check(phone, 1)
            else:
                trace(phone.log.read_text(errors="replace"), arm, totals, 2)
    tap(phone, 188, 944)
    phone.frame("confirm-unlink", lambda f: delta(stopped, f, sheet, 40) > 0.12)
    require(read(ref) == expected, "removal without confirmation")
    if visual:
        visual.check(phone, 2)
    else:
        trace(phone.log.read_text(errors="replace"), arm, totals, 3)
    time.sleep(0.7)
    start = time.monotonic_ns()
    phone.tap(334, 944)
    if not visual:
        wait_action(phone, arm, totals, 4)
    phone.frame("unlinked", lambda f: delta(index, f, card) < 0.02)
    if visual:
        visual.observed(phone, start)
    until = time.monotonic() + 70
    while read(ref) is not None:
        require(time.monotonic() < until, "registration remained on disk")
        time.sleep(0.35)
    text = phone.log.read_text(errors="replace")
    if visual:
        visual.check(phone, 2)
        require(read(copy) is None, "unexpected APK copy after removal")
        return visual.report(apk, cert, len(expected))
    times = trace(text, arm, totals, 4)
    require(scan == scan_report(text, arm=arm, cpus=cpus, size=apk[1], strict=check_scan),
            "scan changed during execution")
    source = input_report(text, size=apk[1], strict=check_input)
    if scan and "digest_turns" in scan:
        require(source and source["backing"] == "resident", "parallel scan needs the original resident version")
    return {"architecture": "aarch64" if arm else "x86_64", "file_sha256": apk[2],
            "certificate_sha256": cert, "apk_bytes": apk[1], "reference_bytes": len(expected),
            "guest_input": source,
            "guest_scan": scan, "guest_install_ms": times[0], "guest_open_ms": times[1:3], "guest_unlink_ms": times[3],
            "code_bytes": totals[0], "calls": totals[1], "steps": totals[2], "dex_files": 6,
            "platform_sdk": 0, "attach_api": 19, "initialized_providers": 4, "pending_providers": 0,
            "application_on_create_entered": True, "application_on_create_returned": False,
            "application_callback": [1, 9446], "application_pending_method": [1, 12856],
            "settings_initializer": [1, 9492], "settings_initializer_returned": True,
            "logger_initializer": [1, 9897], "logger_initialized": True,
            "application_on_create": False, "activity": False}
