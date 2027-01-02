"""A bounded census of a stopped desktop turn. No paths, text or addresses."""
import desktop_failure as detail
import desktop_origin_forks
import desktop_origin_probes

WAIT = ("ready", "futex", "poll", "epoll", "read", "write", "child", "signal", "sleep", "other")
STATES = (*WAIT, "gone")
POLL_SOURCES = ("eventfd", "pipe_read", "pipe_write", "socket", "timerfd",
                "inotify", "pidfd", "epoll", "file", "unix_named", "socketpair")
LIMIT = (1 << 32) - 1


# The request integer is never decoded as a number from the guest.
# Each fixed category covers one or more Linux advice values.
ADVICE = ("dontneed", "free", "remove", "fork", "merge", "hugepage",
          "dontdump", "dodump", "wipe", "cold", "pageout", "populate",
          "dontneed_locked", "collapse", "pattern", "other",
          "guard_install", "guard_remove")


def _advice(text, seen):
    total, bits, first, source, access = text.split("/")
    total, bits, first = (detail.number(n, LIMIT) for n in (total, bits, first))
    invalid = ("Empty", "Unaligned", "Unmapped")
    if (not bits.bit_count() <= total <= seen or bits >= 1 << len(ADVICE)
            or first >= len(ADVICE) or not bits & (1 << first)
            or source not in (*invalid, "Anonymous", "Private", "Shared", "NoExec", "Mixed")
            or access not in ("Unknown", "None", "R", "W", "Rw", "X", "Rx", "Mixed")
            or source in invalid and access != "Unknown"):
        raise ValueError("invalid rejected advice observation")
    labels = [name for i, name in enumerate(ADVICE) if bits & (1 << i)]
    return dict(count=total, requests=labels, first=ADVICE[first],
                source=source, access=access)


def advice_history(current, previous):
    prior = previous.get("rejected_advice")
    observed = current.get("rejected_advice")
    if not prior and not observed:
        return
    if not observed or prior and any(observed[k] != prior[k] for k in ("first", "source", "access")):
        raise ValueError("inconsistent first advice rejection")
    old = set(prior["requests"]) if prior else set()
    labels = set(observed["requests"])
    delta = observed["count"] - (prior["count"] if prior else 0)
    if not old <= labels or not len(labels - old) <= delta <= current["seen"] - previous["seen"]:
        raise ValueError("inconsistent rejected advice totals")


def _values(text):
    return [detail.number(n, LIMIT) for n in text.split("/")]


POLL_RETURNS = ("ready", "timeouts", "interrupted", "failed")


def _resume(raw, leader):
    values = _values(raw)
    counts = values[:4]
    prefix = values[4:]
    if (len(counts) != 4 or not 0 < sum(counts) <= leader
            or len(prefix) % 2 or len(prefix) > 12 or len(prefix) // 2 >= leader
            or prefix and counts[1] == 0):
        raise ValueError("inconsistent parked poll outcomes")
    calls = []
    for number, error in zip(prefix[::2], prefix[1::2], strict=True):
        if number > 512 or error > 133 and error != 255:
            raise ValueError("unbounded dispatch after a poll timeout")
        calls.append([number, error])
    return dict(zip(POLL_RETURNS, counts, strict=True), after_first_timeout=calls)


def check_resumes(current, previous):
    old, new = previous.get("poll_returns"), current.get("poll_returns")
    if not old:
        return
    if (not new or any(new[k] < old[k] for k in POLL_RETURNS)
            or new["after_first_timeout"][:len(old["after_first_timeout"])] != old["after_first_timeout"]
            or len(new["after_first_timeout"]) - len(old["after_first_timeout"])
            > current["leader"] - previous["leader"]):
        raise ValueError("inconsistent parked poll history")


def _interests(raw, primary):
    slots, sources, reads, writes, *extras = _values(raw)
    if (primary["main"] != "poll" or sources >= 1 << len(POLL_SOURCES)
            or bool(slots) != bool(sources) or sources.bit_count() > slots
            or (reads | writes) & ~sources):
        raise ValueError("inconsistent poll interests")

    def names(mask):
        return [name for i, name in enumerate(POLL_SOURCES) if mask & (1 << i)]

    result = dict(slots=slots, sources=names(sources), read=names(reads), write=names(writes))
    if extras:
        normal, services = extras
        if (normal & ~reads or services > 3 or services and not sources & 512
                or services == 3 and slots <= sources.bit_count()):
            raise ValueError("inconsistent local poll interests")
        result["normal_read_only"] = names(normal)
        result["private_services"] = [name for bit, name in ((1, "wayland"), (2, "session_bus"))
                                      if services & bit]
    return result


def _clock(raw, primary, waiting_children):
    elapsed, main, owner, first, due, timed = map(detail.number, raw.split("/"))
    count, leader = primary["timed"], primary["deadline"]
    if (not count <= timed <= count + waiting_children or due > timed
            or (not leader and main) or (not count and owner) or (not timed and first)
            or (leader and main < owner) or (count and owner < first)
            or (leader and count == 1 and owner != main) or (count == timed and owner != first)
            or bool(due) != bool(timed and first == 0)
            or owner and due > timed - count or main and due == timed):
        raise ValueError("inconsistent startup deadlines")
    return dict(elapsed_ms=elapsed, main_ms=main if leader else None,
                primary_ms=owner if count else None, nearest_ms=first if timed else None,
                due=due, timed=timed)


# Bit order matches runtime/console/recent/startup.rs. These are untrusted
# message categories, never evidence of a successful or failed launch.
TOPICS = ("electron_main", "uncaught_exception", "syntax_error", "missing_module", "native_module",
          "missing_file", "access_denied", "wasm_unavailable", "reference_error", "type_error",
          "range_error", "v8", "wayland", "dbus", "graphics", "sandbox")


MORE_TOPICS = ("process", "thread", "ipc", "memory", "files", "renderer", "network", "base",
               "browser", "service", "media", "ui", "other_chromium", "chromium_warning", "chromium_info")


def _topics(mask, kinds, before, delta):
    if mask >= 1 << len(kinds):
        raise ValueError("unknown startup stderr topic")
    names = [name for i, name in enumerate(kinds) if mask & (1 << i)]
    added = set(names) - set(before)
    # One complete record has at most one category besides the two
    # optional prologue labels. Never infer a topic from an unseen record.
    if (delta < 0 or added and not delta or len(added.difference(TOPICS[:2])) > delta
            or not set(before) <= set(names)):
        raise ValueError("inconsistent startup stderr history")
    return names


def _messages(values, fields, old):
    writes, complete, mask, *fragments = values
    primary = fields["activity"]["primary"]
    seen = primary["seen"] if primary else fields["calls"]
    if not complete <= writes <= min(seen, LIMIT):
        raise ValueError("inconsistent startup stderr totals")
    previous = old.get("stderr", dict(writes=0, complete=0, topics=[]))
    if "stderr" in old and bool(fragments) != ("reassembled" in previous):
        raise ValueError("mixed startup stderr details")
    delta = complete - previous["complete"]
    remaining = writes - previous["writes"] - delta
    if remaining < 0:
        raise ValueError("inconsistent startup stderr history")
    kinds = TOPICS + MORE_TOPICS if fragments else TOPICS
    names = _topics(mask, kinds, previous["topics"], delta)
    result = dict(writes=writes, complete=complete, topics=names)
    if fragments:
        joined, combined, clipped = fragments
        more = joined - previous.get("reassembled", 0)
        lost = clipped - previous.get("clipped", 0)
        if (complete + 2*joined + clipped > writes or min(more, lost) < 0 or more + lost > remaining):
            raise ValueError("inconsistent startup fragments")
        recovered = _topics(combined, kinds, previous.get("reassembled_topics", []), more)
        result.update(reassembled=joined, reassembled_topics=recovered, clipped=clipped)
    return result


CONSOLE_MARKERS = ("starting_app", "starting_updater", "quitting_secondary",
                   "modules_prefix", "updates_prefix", "blackbox_prefix")


def _console(values, fields, stderr, old):
    writes, lines, mask = values
    primary = fields["activity"]["primary"]
    seen = primary["seen"] if primary else fields["calls"]
    if (not lines <= writes <= LIMIT or writes + stderr["writes"] > seen
            or mask >= 1 << len(CONSOLE_MARKERS)):
        raise ValueError("inconsistent startup console counters")
    previous = old.get("console", dict(writes=0, lines=0, markers=[]))
    names = [name for i, name in enumerate(CONSOLE_MARKERS) if mask & (1 << i)]
    before = previous["markers"]
    if (not set(before) <= set(names)
            or not len(names) - len(before) <= lines - previous["lines"] <= writes - previous["writes"]):
        raise ValueError("inconsistent startup console history")
    return dict(writes=writes, lines=lines, markers=names)


def _reply_queues(values, clients, live, main):
    size, packets, rights, primary, closed, watching, pending = values
    poll = (main or {}).get("poll_interests", {})
    # The display uses streams. Empty writes never enqueue a packet and
    # rights cannot survive its first consumed byte. A poll table can have
    # aliases, but each identified live connection counts only once.
    if (not clients <= packets <= min(size, 1024 * clients) or size > 262144 * clients
            or rights > min(253 * packets, 1024 * clients) or max(primary, closed) > clients
            or watching > min(live, poll.get("slots", 0)) or pending > min(watching, clients)
            or watching + clients - pending > live
            or watching and ("wayland" not in poll.get("private_services", [])
                             or "unix_named" not in poll.get("read", []))):
        raise ValueError("inconsistent display reply queues")
    return dict(unread_bytes=size, unread_packets=packets, unread_rights=rights,
                unread_primary_connector=primary, unread_read_closed=closed,
                main_poll_readers=watching, unread_in_main_poll=pending)


SKIPPED_CONSOLE = ("oversized", "no_newline", "blank", "multiple_lines",
                   "non_ascii", "controls", "continued", "multiple_segments")


def _log_details(values, services, previous):
    # A single complete Chromium header supplies one reason, and at most
    # one ERROR topic. These sets do not associate topics with individual
    # reasons. Keep incomplete ordinary writes out of the marker vocabulary.
    def labels(bits, kinds, before, delta):
        if bits >= (1 << len(kinds)):
            raise ValueError("unknown startup log category")
        names = [name for i, name in enumerate(kinds) if bits & (1 << i)]
        if not set(before) <= set(names) or len(names) - len(before) > delta:
            raise ValueError("inconsistent startup log history")
        return names

    err, out = services["stderr"], services["console"]
    old = previous.get("stderr", {})
    last = previous.get("console", {})
    reasons, topics, shapes = values
    complete = err["complete"] + err["reassembled"]
    delta = complete - old.get("complete", 0) - old.get("reassembled", 0)
    skipped = out["writes"] - out["lines"]
    added = skipped - last.get("writes", 0) + last.get("lines", 0)
    headers = set(TOPICS[11:] + MORE_TOPICS[:-2])
    found = headers.intersection(err["topics"] + err["reassembled_topics"])
    if bool(reasons) != bool(found) or topics and not reasons or bool(shapes) != bool(skipped):
        raise ValueError("unattributed startup log category")
    err["reasons"] = labels(reasons, detail.REASONS[1:], old.get("reasons", []), delta)
    categories = [detail.ERROR_TOPICS[i] for i in range(32, max(detail.ERROR_TOPICS) + 1)]
    err["error_topics"] = labels(topics, categories, old.get("error_topics", []), delta)
    out["unclassified"] = labels(shapes, SKIPPED_CONSOLE, last.get("unclassified", []), added)


def _display_watchers(values, queues):
    # Rows describe sockets still awaiting a client read. Counts can fall as
    # connections drain. Different aliases can be armed and disabled together.
    installed, other, armed, disabled, latched, rebound, registered, polled, read = values
    if (max(values) > queues["unread_by_client"]
            or max(armed, disabled, rebound) > min(installed, registered)
            or latched > armed or max(other, queues["unread_in_main_poll"]) > polled):
        raise ValueError("inconsistent unread display registrations")
    return dict(unread_installed=installed, unread_other_poll=other,
                unread_epoll_read=armed, unread_epoll_disabled=disabled,
                unread_epoll_latched=latched, unread_epoll_rebound=rebound,
                unread_ever_registered=registered, unread_ever_polled=polled,
                unread_previously_read=read)


def services(value, fields, prior):
    """A read-only family snapshot. Counts can outlive the original group."""
    if len(value) > 360:
        raise ValueError("oversized service history")
    (requests, live, partial, pending, streams, datagrams, connects, open_error, connect_error,
     opens, read, mapped, a, b, c, d, *messages) = map(detail.number, value.split("/"))
    slots = [a, b, c, d]
    missing = [number - 1 for number in slots if number]
    if (live > min(fields["clients"], 4) or max(partial, pending) > live
            or requests and not fields["clients"]
            or streams + datagrams > fields["calls"] or max(open_error, connect_error) > 4095
            or open_error and not streams or connect_error and not connects
            or (read or mapped) and not opens or read > fields["read"] or mapped > fields["mapped"]
            or max(slots) > 512 or any(slots[len(missing):]) or len(set(missing)) != len(missing)
            or len(missing) > fields["unsupported"]):
        raise ValueError("inconsistent startup service counters")
    result = dict(wayland=dict(requests=requests, live=live, partial=partial, pending=pending),
                  ip=dict(streams=streams, datagrams=datagrams, connects=connects,
                          open_error=open_error, connect_error=connect_error),
                  archive=dict(opens=opens, read=read, mapped=mapped), unsupported_numbers=missing)
    # The extra word exists only for a sealed extension. It records the
    # authenticated allocation and an RX mapping of that exact allocation.
    if len(messages) == 31:
        status = messages.pop()
        if status not in (1, 3, 7):
            raise ValueError("invalid extension observation")
        result["addon"] = dict(verified=bool(status & 2), rx_mapped=bool(status & 4))
    observations = details = None
    if len(messages) in (27, 30):
        observations, messages = messages[:9], messages[9:]
        if len(messages) == 21:
            details, messages = messages[:3], messages[3:]
    console = None
    if len(messages) == 18:
        console = messages[6:9]
        messages = messages[:6] + messages[9:]
    if len(messages) in (8, 15):
        messages, queues = messages[:6], messages[6:]
        server, client, *remaining = queues
        if max(server, client) > live:
            raise ValueError("invalid pending local socket directions")
        result["wayland"].update(unread_by_server=server, unread_by_client=client)
        if remaining:
            summary = _reply_queues(remaining, client, live, fields["activity"]["primary"])
            result["wayland"].update(summary)
    elif len(messages) not in (0, 3):
        raise ValueError("unexpected startup service record width")
    if messages:
        result["stderr"] = _messages(messages, fields, prior.get("services", {}))
    if console is not None:
        result["console"] = _console(console, fields, result["stderr"], prior.get("services", {}))
    if observations is not None:
        result["wayland"].update(_display_watchers(observations, result["wayland"]))
    if details is not None:
        _log_details(details, result, prior.get("services", {}))
    if "services" in prior:
        old = prior["services"]
        if (("addon" in old) != ("addon" in result)
                or any(seen and not result["addon"][key] for key, seen in old.get("addon", {}).items())):
            raise ValueError("inconsistent extension history")
        if ("reasons" in old.get("stderr", {})) != (details is not None):
            raise ValueError("mixed startup log formats")
        if ("unread_installed" in old["wayland"]) != (observations is not None):
            raise ValueError("mixed display registration formats")
        if ("console" in old) != ("console" in result):
            raise ValueError("mixed startup console observations")
        if ("unread_bytes" in result["wayland"]) != ("unread_bytes" in old["wayland"]):
            raise ValueError("mixed display reply observations")
        if bool(messages) != ("stderr" in old):
            raise ValueError("mixed startup stderr formats")
        cumulative = (("wayland", ("requests",)), ("ip", ("streams", "datagrams", "connects")),
                      ("archive", ("opens", "read", "mapped")))
        omitted = old["unsupported_numbers"]
        if (missing[:len(omitted)] != omitted
                or any(result[key][name] < old[key][name] for key, names in cumulative for name in names)):
            raise ValueError("startup service totals decreased")
    return result


def parse(value, calls):
    """The selected group can be a child. The histories always describe the original group."""
    if len(value) > 754 + desktop_origin_probes.LIMIT + desktop_origin_forks.IPC_LIMIT:
        raise ValueError("oversized startup history")
    head, fields = value.split(" waits=")
    groups, peers, runnable = _values(head)
    if not groups or runnable > peers or groups == 1 and peers:
        raise ValueError("inconsistent startup population")
    result = dict(groups=groups, child_threads=peers, child_ready=runnable)
    if fields == "-":
        return dict(result, primary=None)
    body, marker, masks = fields.partition(" assets=")
    body, staged, forks = body.partition(" forks=")
    body, measured_files, probes = body.partition(" probes=")
    existing = len(value) - len(measured_files) - len(probes)
    ipc = 1 + len(forks.rsplit("/", 1)[1]) if forks.count("/") == 27 else 0
    if (ipc > desktop_origin_forks.IPC_LIMIT or existing - ipc > 754
            or existing - len(staged) - len(forks) > 640):
        raise ValueError("oversized startup history")
    body, rejected, advice = body.partition(" advice=")
    body, polled, counts_text = body.partition(" epolls=")
    body, tracked, interests = body.partition(" interests=")
    body, measured, times = body.partition(" clock=")
    waits, *rest = body.split(" ")
    state, deadline, *counts, timed = _values(waits)
    buckets = dict(zip(WAIT, counts, strict=True))
    possible = sum(buckets[k] for k in ("futex", "poll", "epoll", "signal", "sleep", "other"))
    if (state >= len(STATES) or deadline > 1 or state < len(WAIT) and not counts[state]
            or deadline and STATES[state] not in ("futex", "poll", "epoll", "signal", "sleep", "other")
            or deadline > timed or not buckets["sleep"] <= timed <= possible
            or STATES[state] == "sleep" and not deadline):
        raise ValueError("inconsistent primary waits")
    primary = dict(main=STATES[state], deadline=bool(deadline), waits=buckets, timed=timed)
    for field, token in zip(("seen", "leader", "recent", "errors", "files"), rest, strict=True):
        name, raw = token.split("=")
        if name != field:
            raise ValueError("unexpected primary field")
        primary[field] = detail.number(raw, LIMIT) if field in ("seen", "leader") else detail.rows(raw, field)
    if (not primary["leader"] <= primary["seen"] <= calls
            or len(primary["recent"]) > 6 or len(primary["errors"]) > 4 or len(primary["files"]) > 4):
        raise ValueError("inconsistent primary history")
    for rows in (primary["recent"], primary["errors"]):
        if any(role not in (1, 2) for role, *_ in rows):
            raise ValueError("non-primary startup history")
        if (sum(row[3] for row in rows) > primary["seen"]
                or sum(row[3] for row in rows if row[0] == 1) > primary["leader"]):
            raise ValueError("unbound primary call")
    if measured:
        times, resumed, outcomes = times.partition(" resume=")
        result["clock"] = _clock(times, primary, peers - runnable)
        if resumed:
            primary["poll_returns"] = _resume(outcomes, primary["leader"])
    if tracked:
        primary["poll_interests"] = _interests(interests, primary)
    if polled:
        checks, ready = map(detail.number, counts_text.split("/"))
        if not checks or ready > checks:
            raise ValueError("inconsistent epoll readiness")
        primary["poll_epoll"] = dict(checks=checks, ready=ready)
    if rejected:
        primary["rejected_advice"] = _advice(advice, primary["seen"])
    if marker:
        primary["origin_assets"] = detail.origin_assets(masks, calls)
    if staged:
        primary["process_launch"] = desktop_origin_forks.parse(forks, primary, calls)
    if measured_files:
        primary["profile_files"] = desktop_origin_probes.parse(probes, primary)
    return dict(result, primary=primary)
