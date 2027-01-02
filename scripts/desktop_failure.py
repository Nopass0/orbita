"""Validate fixed, bounded, numeric records for a single failed GUI launch."""
import re

PREFIX = "usb-failure: "
PROTECTION = (None, "writable_code", "no_exec", "shared_ceiling", "read_only", "filter")
COUNTERS = ("pid", "error", "calls", "unsupported", "children", "clients", "protocol", "commits",
            "opened", "used", "opens", "read", "mapped", "terminal")
NUMBER = re.compile(r"(?:0|[1-9][0-9]{0,19})")
MASK = (1 << 64) - 1
EVENTS = ("missing", "child_fault", "main_fault")
ROLES = (None, "primary_main", "primary_worker", "child_main", "child_worker")
PHASES = (None, "before_client", "connected", "configured", "committed")
KINDS = (None, "invalid_opcode", "general_protection_idt3", "general_protection",
         "page_missing", "page_protection", "other_exception", "page_denied", "unclassified_kill")
VECTORS = (None, 6, 13, 13, 14, 14, None, None, None)
ACCESS = (None, "read", "write", "execute")
ZONE = {0: None, 1: "low_page", 5: "other"}
LEVELS = (None, "Fatal", "Error", "Warning", "Info")
DOMAINS = (None, "Process", "Thread", "Sandbox", "Dbus", "Ipc", "Memory", "Files", "Graphics",
           "Renderer", "Network", "V8", "Wayland", "Base", "Browser", "Component", "Media",
           "Service", "Ui", "Other")
REASONS = (None, "Missing", "Gone", "NotDirectory", "Denied", "Forbidden", "Invalid", "Descriptor",
           "FileLimit", "Storage", "Allocation", "Unsupported", "Refused", "Reset", "Pipe",
           "Retry", "Connect", "Timeout", "Check", "Other")


TOPICS = (None, "Execute", "Zygote", "Sandbox", "Namespace", "SharedMemory",
          "IcuData", "V8Snapshot", "Launch", "WorkingDirectory", "Descriptor",
          "ResourceBundle", "CrashReporter", "Library", "ProfileLock", "Proc")


# Disjoint from FATAL topics. Never promote an ERROR into a fatal diagnosis.
ERROR_TOPICS = dict(enumerate((
    "InvalidOrbitaModule", "InvalidImage", "SharedObjectOpen", "SharedObjectMapping",
    "SymbolLookup", "StaticTls", "LibraryLoad", "WidgetLoad", "NativeLibrary",
    "Widget", "ResourceBundle", "V8Snapshot", "Locale", "Profile", "CrashReporter",
    "BrowserStartup", "Extension", "Sandbox", "Renderer", "Database",
), start=32))


KERNEL_FAULTS = {"Orbita OS panic": "panic", "PANIC:": "panic", "Exception Type": "exception",
                 "Orbita OS: allocation failure": "allocation"}
LAYOUT = re.compile(r"Orbita OS: allocation failure size=([1-9][0-9]{0,18}) align=([1-9][0-9]{0,18})")


# The x86 fault handler also reports recoverable *user* faults. Match
# only its privileged code segment, before any optional diagnostic dump.
VECTORS_X86 = {"#BP breakpoint": 3, "#UD invalid opcode": 6, "#DF double fault": 8,
               "#GP general protection": 13, "#PF page fault": 14}
_HEX = r"0x[0-9a-f]{1,16}"
_CPU = re.compile(
    r"Orbita OS FAULT: (" + "|".join(map(re.escape, VECTORS_X86)) + r") rip=" + _HEX
    + r"(?: cr2=" + _HEX + r")? err=" + _HEX + r" cs=0x8 rsp=" + _HEX + r"(?= |\r|\n|$)")


def kernel_stop(log):
    """Keep only the prefix before the first fatal marker and a closed category.

    Recognize partial panic and allocation messages. The CPU handler
    needs its own privilege check. Export no register or message text.
    """
    found = [(log.index(mark), kind) for mark, kind in KERNEL_FAULTS.items() if mark in log]
    fault = _CPU.search(log)
    if fault:
        found.append((fault.start(), "cpu"))
    if not found:
        return log, None
    pos, kind = min(found)
    report = dict(kind=kind)
    if kind == "cpu":
        report["vector"] = VECTORS_X86[fault[1]]
    if kind == "allocation":
        line, end, _ = log[pos:].partition("\n")
        match = LAYOUT.fullmatch(line.removesuffix("\r"))
        if end and match:
            size, align = map(int, match.groups())
            rounded = (size + align - 1) & -align
            if align & (align - 1) == 0 and rounded < 1 << 63:
                report.update(size=size, align=align)
    return log[:pos], report


def number(text, maximum=MASK):
    if not NUMBER.fullmatch(text) or int(text) > maximum:
        raise ValueError("bad numeric field")
    return int(text)


def rows(value, name):
    if value == "-":
        return []
    groups = value.split(",")
    if len(groups) > (12 if name == "recent" else 8):
        raise ValueError("history overflow")
    result = []
    maxima = (7, 9, 10) if name == "files" else (4, 512, 255, 255)
    for group in groups:
        record = [number(item, limit) for item, limit in zip(group.split("/"), maxima, strict=True)]
        if record[0] == 0:
            raise ValueError("empty operation")
        if name != "files":
            error, count = record[-2:]
            if not count or 133 < error < 255 or (name == "errors" and not error):
                raise ValueError("inconsistent call record")
        result.append(record)
    return result


def event(value, name, receipt, *, details=False):
    """A bounded numeric code indexes a local vocabulary. No client strings."""
    if value == "-":
        return None
    parts = value.split("/")
    if name == "missing":
        role, syscall, phase = [number(v, n) for v, n in zip(parts, (4, 512, 4), strict=True)]
    else:
        topic = number(parts.pop(), max(ERROR_TOPICS)) if details else 0
        limits = (4, 4, 8, 3, 5, 5, 4, 19, 19)
        role, phase, kind, access, target, stack, level, domain, reason = [
            number(v, n) for v, n in zip(parts, limits, strict=True)
        ]
    if (not role or phase >= 2 and not receipt["clients"]
            or phase == 4 and not receipt["commits"]):
        raise ValueError("unconfirmed failure role or display phase")
    result = dict(role=ROLES[role], phase=PHASES[phase])
    if name == "missing":
        return dict(result, number=syscall if syscall < 512 else None)
    if ((name == "child_fault") != (role >= 3)
            or name == "main_fault" and role + 1 != receipt["terminal"]
            or not kind or target not in ZONE or stack not in ZONE
            or topic and not ((level == 1 and topic < len(TOPICS)) or (level == 2 and topic in ERROR_TOPICS))
            or not bool(level) == bool(domain) == bool(reason)):
        raise ValueError("invalid failure domain, owner or exception class")
    if kind in (4, 5):
        valid = access and target and stack
    elif kind == 7:
        valid = not (target or stack)
    elif kind == 8:
        valid = not (access or target or stack)
    else:
        valid = stack and not (access or target)
    if not valid:
        raise ValueError("inconsistent hardware exception")
    result.update(kind=KINDS[kind], vector=VECTORS[kind], access=ACCESS[access],
                  target=ZONE[target], stack=ZONE[stack])
    if level:
        result["last_stderr"] = dict(level=LEVELS[level], domain=DOMAINS[domain], reason=REASONS[reason])
        if topic:
            result["last_stderr"]["topic"] = TOPICS[topic] if level == 1 else ERROR_TOPICS[topic]
    return result


def child_rows(tokens, child):
    """Use the first faulted group's frozen records, never the parent's tail."""
    errors, files = tokens
    if not errors.startswith("ce=") or not files.startswith("cf="):
        raise ValueError("unexpected child fields")
    failed = rows(errors[3:], "errors")
    lookups = rows(files[3:], "files")
    if (max(len(failed), len(lookups)) > 2 or any(item[0] < 3 for item in failed)
            or child is None and (failed or lookups)):
        raise ValueError("inconsistent child history")
    if child is not None:
        child.update(errors=failed, files=lookups)


PROC = (None, "root", "task_list", "task", "descriptors", "status", "namespace", "user_map", "other")


EXEC_TARGETS = (None, "self_link", "active_image", "shell", "crash_reporter", "sandbox_helper",
                "other_absolute", "other_relative")


def waited(fields):
    """One consumed wait of the stopped child. Pointers, paths and ids are unavailable."""
    if len(fields) != 3 or not all(x.startswith(k) for x, k in zip(fields, ("waited=", "calls=", "failed="))):
        raise ValueError("bad nested process record")
    api, copied, executed, status, target = [
        number(v, limit) for v, limit in zip(fields[0][7:].split("/"), (2, 1, 1, 255 << 8, 7), strict=True)
    ]
    recent = rows(fields[1][6:], "recent")
    errors = rows(fields[2][7:], "errors")
    if (not api or status & 255 and status > 64 or len(recent) > 4 or len(errors) > 2
            or any(item[0] not in (3, 4) for item in recent + errors)):
        raise ValueError("inconsistent nested process activity")
    data = dict(api=api, copied=copied, exec=executed, status=status, last_request=EXEC_TARGETS[target],
                recent=recent, errors=errors)
    if status & 255:
        data["child_signal"] = status
    else:
        data["child_exit"] = status >> 8
    return data


def add_child(line, job):
    """Join a bounded companion record only to its first stopped child and current job."""
    failure = job.get("failure")
    child = failure and failure.get("child_fault")
    if (not child or "proc" in child or "files" not in child or "exit" in job
            or len(line) > 480 or not line.startswith("usb-child: ")):
        raise ValueError("unexpected child history")
    fields = line.removeprefix("usb-child: ").split(" ")
    if len(fields) not in (3, 6) or fields[0] != f"pid={job.get('pid')}" or not fields[1].startswith("recent=") \
            or not fields[2].startswith("proc="):
        raise ValueError("unknown child history field")
    recent = rows(fields[1][7:], "recent")
    if len(recent) > 10 or any(call[0] not in (3, 4) for call in recent):
        raise ValueError("invalid child activity")
    proc = []
    if fields[2] != "proc=-":
        for row in fields[2][5:].split(","):
            op, location = [number(v, limit) for v, limit in zip(row.split("/"), (7, 8), strict=True)]
            if op == 0 or len(proc) == 8:
                raise ValueError("invalid proc activity")
            proc.append([op, PROC[location]])
    # The final two slots appear independently in both records.
    if [[op, kind is not None] for op, kind in proc[-2:]] != [
            [op, area == 1] for op, area, _ in child["files"]]:
        raise ValueError("child file records disagree")
    if len(fields) == 6:
        child["waited"] = waited(fields[3:])
    child.update(recent=recent, proc=proc)


WAIT_FIELDS = ("pid", "error", "children", "protocol", "exit_call", "reaped", "api", "copied", "exec", "status")


OPERATIONS = ("other", "mmap_anon", "mmap_file", "mprotect", "mremap", "madvise", "clone",
              "write", "writev", "read", "truncate", "fallocate", "socket", "exec", "transfer")


def allocation_failures(raw, count):
    """Coarse MiB samples for ENOMEM, including address-space policy refusals."""
    mask, first, last, size, free, resident, capacity, extent = (
        number(value, maximum) for value, maximum in zip(
            raw.split("/"), ((1 << len(OPERATIONS)) - 1, len(OPERATIONS) - 1, len(OPERATIONS) - 1,
                             65535, 65535, 65535, 512, 512), strict=True))
    if (not mask & (1 << first) or not mask & (1 << last)
            or mask.bit_count() + int(first == last and mask.bit_count() > 1) > count
            or size and first not in (1, 2, 3, 4, 5, 7, 9, 10, 11)
            or capacity > extent
            or extent and not any(mask & (1 << n) for n in (0, 7, 8, 10, 11, 14))):
        raise ValueError("inconsistent ENOMEM report")
    row = dict(operations=[name for i, name in enumerate(OPERATIONS) if mask & (1 << i)],
               first=OPERATIONS[first], last=OPERATIONS[last], requested_mib=size,
               free_heap_mib=None if free == 65535 else free, resident_mib=resident)
    if extent:
        row["file_growth"] = dict(capacity_mib=capacity, extent_mib=extent)
    return row


def block_counts(raw):
    """Group peaks and saturating event counters, with no file identities."""
    keys = ("physical_peak_64k", "heap_peak_64k", "physical_limit", "frame_reserve",
            "short_batch", "heap_limit", "heap_reserve", "heap_allocation",
            "missing_owner", "split_heap", "other")
    row = {key: number(value, maximum) for key, value, maximum in zip(
        keys, raw.split("/"), (8192, 8192) + (65535,) * 9, strict=True)}
    if (not any(row.values())
            or row["physical_limit"] and row["physical_peak_64k"] != 8192
            or row["heap_limit"] and row["heap_peak_64k"] != 8192
            or row["split_heap"] and not row["heap_peak_64k"]):
        raise ValueError("inconsistent file block report")
    return row


def child_io(raw):
    """Decode fixed syscall counters for the last reaped, exec'd child only."""
    fields = ("stream", "datagram", "resolver", "trust", "statfs")
    failures = ("enospc", "edquot", "erofs", "enomem")
    raw, blocks, counts = raw.partition(" blocks=")
    raw, marker, oom = raw.partition(" oom=")
    columns = raw.split("/")
    if len(columns) != 2 * len(fields) + len(failures):
        raise ValueError("unknown child I/O layout")
    row = {}
    for index, name in enumerate(fields):
        calls = number(columns[2 * index], 65535)
        first = number(columns[2 * index + 1], 255)
        if (not calls and first) or 133 < first < 255:
            raise ValueError("inconsistent child I/O failure")
        row[name] = dict(calls=calls, first_errno=first)
    for key, value in zip(failures, columns[2 * len(fields):], strict=True):
        row[key] = number(value, 65535)
    if blocks:
        row["blocks"] = block_counts(counts)
    elif not any(number(item) for item in columns):
        raise ValueError("empty child I/O report")
    if marker:
        row["allocation"] = allocation_failures(oom, row["enomem"])
    return row


# Fixed schema from runtime/wayland/rejection.rs. Method 32 includes larger
# unknown values. The display never publishes request data or object IDs.
WAYLAND_INTERFACES = (
    "transport", "wl_display", "wl_registry", "wl_compositor", "wl_output",
    "zxdg_output_manager_v1", "zxdg_output_v1", "wl_seat", "wl_pointer", "wl_keyboard",
    "wl_shm", "wl_shm_pool", "wl_buffer", "wl_region", "wl_callback", "wl_surface",
    "xdg_wm_base", "xdg_surface", "xdg_toplevel", "zxdg_decoration_manager_v1",
    "zxdg_toplevel_decoration_v1", "xdg_positioner", "xdg_popup",
    "wl_data_device_manager", "wl_data_device", "wl_data_source", "wl_data_offer",
)
WAYLAND_REASONS = (
    "other", "unknown_object", "object_id", "unsupported", "shell_or_stale_serial",
    "global", "receive", "send", "stream_limit", "arguments", "surface", "before_configure",
    "buffer", "mapping", "role", "geometry",
)


def next_program(raw):
    """Only primary lookups and the first exec target after a successful helper wait."""
    calls, api, first, last, kind, size, mode, probes, failed, lookup, error = (
        number(value, maximum) for value, maximum in zip(
            raw.split("/"), (65535, 2, 255, 255, 8, 65535, 2, 65535, 65535, 5, 255), strict=True))
    if (not (calls or probes) or bool(api) != bool(calls)
            or not calls and (first or last or kind)
            or calls == 1 and first != last or api == 2 and kind
            or not kind and (size or mode) or kind == 4 and size > 512
            or failed > probes or bool(failed) != bool(lookup) or bool(failed) != bool(error)
            or any(133 < n < 255 for n in (first, last, error))):
        raise ValueError("inconsistent post-wait operation")
    return dict(attempts=calls, first_api=(None, "execve", "execveat")[api],
                first_errno=first, last_errno=last,
                first_target=(None, "tool_name", "current_image", "mounted_data", "private_blocks",
                              "resident", "pending", "directory", "unlisted")[kind],
                size_mib=size, executable_mode=(None, False, True)[mode],
                lookups=probes, failed_lookups=failed,
                last_failed_lookup=(None, "open", "stat", "access", "readlink", "chdir")[lookup],
                lookup_errno=error)


def consume_wait(line, job):
    """Preserve the raw exit status. A return to Files says nothing about installation."""
    if ("mount_ms" not in job or "wait" in job or "exit" in job or "failure" in job
            or not line.startswith("usb-wait: ") or len(line) > 504):
        raise ValueError("unexpected post-window report")
    body, rejected, fields = line.partition(" reject=")
    body, observed, following = body.partition(" next=")
    base, marker, io = body.partition(" io=")
    if len(base) > 220:
        raise ValueError("oversized wait report")
    row = {}
    for field, value in zip(WAIT_FIELDS, base[10:].split(" "), strict=True):
        key, raw = value.split("=")
        if key != field:
            raise ValueError("unknown post-window field")
        row[key] = number(raw)
    if (row.pop("pid") != job["pid"] or row["exit_call"] not in (0, 60, 231)
            or row["api"] not in (0, 1, 2) or row["reaped"] >= 1 << 32
            or any(row[k] > 1 for k in ("error", "copied", "exec"))
            or bool(row["api"]) != bool(row["reaped"])):
        raise ValueError("invalid wait report")
    raw = row["status"]
    if (not row["reaped"] and (raw or row["exec"] or row["copied"])
            or raw > 255 << 8 or raw & 255 and raw > 64):
        raise ValueError("bad wait status")
    if row["reaped"]:
        if raw & 255:
            row["child_signal"] = raw
        else:
            row["child_exit"] = raw >> 8
    if observed:
        if not row["exec"] or not row["reaped"] or raw:
            raise ValueError("no successful child exec before primary operation")
        row["next"] = next_program(following)
    if rejected:
        interface, method, reason = fields.split("/")
        index = number(interface, len(WAYLAND_INTERFACES) - 1)
        code = number(method, 32)
        if not row["protocol"] or not index and code:
            raise ValueError("display rejection without a matching error")
        row["first_rejection"] = dict(interface=WAYLAND_INTERFACES[index], opcode=code,
                                      reason=WAYLAND_REASONS[number(reason, len(WAYLAND_REASONS) - 1)])
    if marker:
        if not row["exec"] or "child_io" in job:
            raise ValueError("I/O without a matching child exec")
        job["child_io"] = child_io(io)
    job["wait"] = row


def parse(line, job):
    """Match the current job before its first window or exit. Never return log text."""
    if any(key in job for key in ("mount_ms", "exit", "failure")):
        raise ValueError("stale failure receipt")
    return _decode(line, job.get("pid"), PREFIX)


def after_window(line, job):
    """Only a matching abnormal stop after presentation can carry this record."""
    wait = job.get("wait")
    if ("mount_ms" not in job or "exit" in job or "window_stop" in job
            or "failure" in job or not wait or wait["error"] != 1):
        raise ValueError("unexpected window failure")
    result = _decode(line, job.get("pid"), "usb-window-stop: ")
    if (result["error"] != 1 or "main_fault" not in result
            or not result["clients"] or not result["commits"]
            or any(result[k] != wait[k] for k in ("protocol", "children"))):
        raise ValueError("inconsistent window failure")
    job["window_stop"] = result


# Fixed order shared with the isolated origin collector. ENOENT is a
# lookup result, not a claim about which dependency caused an exit.
ASSETS = ("app_archive", "fallback_archive", "loose_package", "build_info",
          "crash_reporter", "sandbox_helper", "graphics", "updater_addon",
          "updater_launcher", "other_addon", "unpacked_data", "other_archive")


# The high bit of each of the five original words describes one link
# outcome, never an asset stat/open. Bit 12 in the first word tags
# four private directory outcomes in the remaining original words.
MKDIR = ("configuration", "profile", "logs", "error")
MKDIR_FAILURE = ("missing_parent", "denied", "not_directory", "other_error")
PROFILE_ASSETS = {13: "profile_module", 14: "profile_addon"}
LOCK_OUTCOMES = ("read", "created", "absent", "occupied", "other_error")


def origin_assets(value, calls):
    masks = value.split("/")
    result = {}
    keys = ("stat", "open", "missing", "denied", "other_error")
    # The optional sixth word holds successful access probes and the
    # first direct child reporter exec after the owner's archive open.
    if len(masks) == 6:
        if masks[-1] == "0":
            raise ValueError("empty origin access mask")
        keys += ("access",)
    directories = False
    for slot, (key, text) in enumerate(zip(keys, masks, strict=True)):
        bits = number(text, 0xcffff if key == "other_error" else 0xffff)
        detail, bits = divmod(bits, 1 << 16)
        if detail and not bits & (1 << 12):
            raise ValueError("mkdir failure without an error marker")
        if key == "access":
            flags = bits & ((1 << 12) | (1 << 15))
            if flags:
                if "app_archive" not in result["open"]:
                    raise ValueError("reporter without an admitted archive")
                status = {4096: "missing", 32768: "accepted", 36864: "error"}[flags]
                result["reporter_exec"] = [status]
                bits &= ~flags
                if not bits:
                    continue
        result[key] = [name for i, name in enumerate(ASSETS) if bits & (1 << i)]
        result[key].extend(name for i, name in PROFILE_ASSETS.items() if bits & (1 << i))
        if bits & (1 << 15):
            result.setdefault("singleton_lock", []).append(LOCK_OUTCOMES[slot])
        if bits & (1 << 12):
            if slot == 0:
                directories = True
            else:
                status = MKDIR[slot - 1]
                if detail:
                    stage, code = divmod(detail - 1, len(MKDIR_FAILURE))
                    status = f"{MKDIR[stage]}_{MKDIR_FAILURE[code]}"
                result.setdefault("profile_mkdir", []).append(status)
    if directories != ("profile_mkdir" in result):
        raise ValueError("incomplete private mkdir observation")
    if not 0 < sum(map(len, result.values())) <= calls:
        raise ValueError("inconsistent origin resource observations")
    return result


def _decode(line, owner, prefix):
    if len(line) > 896 or not line.startswith(prefix):
        raise ValueError("unknown failure receipt")
    receipt = {}
    tokens = line[len(prefix):].split(" ")
    fields = (*COUNTERS, "recent", "errors", "files")
    # Recognize only complete revisions. Legacy records end after files
    # or after main_fault. Extended faults have one extra numeric topic.
    tail = tokens[len(fields):]
    assets = None
    if len(tail) in (len(EVENTS) + 3, len(EVENTS) + 4) and tail[-1].startswith("assets="):
        assets = tail.pop()[7:]
    policy = len(tail) == len(EVENTS) + 3 and tail[-1].startswith("mp=")
    if policy:
        code = number(tail.pop()[3:], len(PROTECTION) - 1)
    details = len(tail) == len(EVENTS) + 2
    if tail and not details and len(tail) != len(EVENTS):
        raise ValueError("partial failure receipt")
    for key, token in zip(fields, tokens[:len(fields)], strict=True):
        name, _, value = token.partition("=")
        if name != key:
            raise ValueError("unknown failure key")
        receipt[key] = number(value) if key in COUNTERS else rows(value, key)
    if receipt.pop("pid") != owner:
        raise ValueError("unrelated owner")
    if (receipt["error"] > 1 or receipt["terminal"] not in (0, 2, 3, 4)
            or receipt["terminal"] and not receipt["error"]
            or receipt["unsupported"] > receipt["calls"]
            or not receipt["used"] <= receipt["opened"] <= min(32, receipt["opens"])
            or bool(receipt["used"]) != bool(receipt["read"] or receipt["mapped"])
            or bool(receipt["opens"]) != bool(receipt["opened"])):
        raise ValueError("inconsistent failure receipt")
    if tail:
        for key, token in zip(EVENTS, tail[:len(EVENTS)], strict=True):
            name, _, value = token.partition("=")
            if name != key:
                raise ValueError("unknown failure detail")
            receipt[key] = event(value, key, receipt, details=details)
        if details:
            child_rows(tail[len(EVENTS):], receipt["child_fault"])
        if assets is not None:
            receipt["origin_assets"] = origin_assets(assets, receipt["calls"])
        if policy:
            matches = [i for i, item in enumerate(receipt["errors"]) if item[:3] == [1, 10, 13]]
            if not matches or not code:
                raise ValueError("unbound primary memory protection code")
            receipt["protection"] = dict(error_index=matches[-1], reason=PROTECTION[code])
        if (bool(receipt["missing"]) != bool(receipt["unsupported"])
                or bool(receipt["main_fault"]) != (receipt["terminal"] in (2, 3))
                or receipt["children"] and not receipt["child_fault"]
                or receipt["child_fault"] and not (receipt["children"] or
                      receipt["error"] and receipt["terminal"] in (0, 4))):
            raise ValueError("inconsistent first failure details")
    return receipt
