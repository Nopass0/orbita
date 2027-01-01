"""Observe fixed public pages. The recorded watch-button test requires separate opt-in."""

import hashlib
import json
import re
import time
from pathlib import Path

from web_timings import PAGE, REPLY, SCRIPT, SCRIPT_MIMES, START, overlap, presentation, script_profiles, timings
from web_v8 import COMMITTED, FAILED, PINNED, STARTED


SCRIPT_GUEST = {"cpus": 2, "memory_mib": 3072}
HOSTS = ("www.youtube.com", "www.twitch.tv")
# A short spoken clip and a public space agency's channel. No account,
# arbitrary URL, stream selection, user-defined coordinates or script injection.
WATCH = ("/watch?v=jNQXAC9IVRw", "/nasa")


def plan(site, watch):
    """Keep the default transition test. A cold run opens exactly one fixed URL."""
    sites = ("youtube", "twitch")
    indices = range(len(sites)) if site == "both" else (sites.index(site),)
    return [(HOSTS[i], WATCH[i] if watch else "/", ("watch", "channel")[i] if watch else "home")
            for i in indices]


def response_kind(mime):
    # These are fixed labels, never arbitrary header values. Separate legacy
    # MIME spellings to measure the impact of new JavaScript support.
    kind = mime.split(";", 1)[0].strip().lower()
    if kind in ("text/javascript", "application/javascript",
                "application/ecmascript", "text/ecmascript"):
        return "js"
    if kind in SCRIPT_MIMES:
        return "legacy_js"
    if kind in ("application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl"):
        return "hls"
    if kind == "application/dash+xml":
        return "dash"
    if kind.startswith(("audio/", "video/")):
        return "media"
    if kind.startswith("image/"):
        return "image"
    return {"text/css": "css", "text/plain": "text", "text/html": "html",
            "application/octet-stream": "octets", "application/json": "json",
            "application/wasm": "wasm", "": "empty"}.get(kind, "other")


# Keep this allowlist in sync with apps/browser/transport.rs. Legacy serial
# output could include server text or paths. Never use those as report keys.
TRANSPORT = frozenset((
    "NO_ADAPTER", "OFFLINE", "IPv6", "NO_DNS", "DNS_TIMEOUT", "DNS_NXDOMAIN", "DNS",
    "PROXY_CONNECT_403", "PROXY_CONNECT_407", "TEST_PROFILE", "PROXY_CONNECT",
    "HTTP_TIMEOUT", "BODY_SIZE", "SCRIPT_SIZE", "HEADER_SIZE", "BODY_TRUNCATED",
    "CONTENT_ENCODING", "REDIRECT_POLICY", "REDIRECT_LIMIT", "HTTP_MEMORY",
    "HTTP_BUSY", "HTTP_FRAMING", "TCP_CLOSED", "TLS_RANDOM", "TLS_CLOCK",
    "TLS_CERTIFICATE", "TLS", "CORS", "NETWORK",
    "CORS_MISSING", "CORS_DUPLICATE", "CORS_MISMATCH",
    "RESOURCE_DENIED", "ORIGIN_BLOCKED", "TICKET_MISSING", "HTTP_CLOSING", "DECODED_SIZE",
    "BROTLI_WINDOW", "BROTLI_MEMORY", "INVALID_URL", "INVALID_HOST", "APK_SIZE", "ISOLATED_HTTPS",
))


def transport_code(reason):
    """Recognize the pre-category CONNECT marker in archived guest logs."""
    if reason == "Прокси запретил соединение с сайтом":
        return "PROXY_CONNECT_403"
    return reason if reason in TRANSPORT else "NETWORK"


def transport_counts(calls):
    """Count a failed ticket once, independently of final HTTP responses."""
    groups = {}
    for item in calls.values():
        if "error" in item:
            code = transport_code(item["error"])
            groups[code] = groups.get(code, 0) + 1
    return groups


SCRIPT_BOUND = re.compile(
    r"web-online: timing ([1-9][0-9]{0,19}) script_(wire|gzip|inflate|declared_mib) "
    r"([0-9]{1,20}) ([1-9][0-9]{0,7})")


def script_overflows(log, calls):
    """Associate local byte limits with failed tickets, never response text."""
    records = {}
    for line in log.splitlines():
        hit = SCRIPT_BOUND.fullmatch(line)
        if not hit:
            continue
        ticket, stage, stamp, value = hit.groups()
        ticket, stamp, value = int(ticket), int(stamp), int(value)
        call = calls.get(ticket, {})
        if (max(ticket, stamp) >= 1 << 64 or call.get("error") != "SCRIPT_SIZE"
                or "status" in call or stamp < call.get("start_us", 0)):
            continue
        records.setdefault(ticket, []).append((stage, stamp, value))
    failures = []
    for rows in records.values():
        stage, stamp, cap = rows[0]
        if stage == "declared_mib" or not (2 << 20) < cap <= (12 << 20):
            continue
        item = dict(stage=stage, limit_bytes=cap)
        if len(rows) > 1:
            key, later, band = rows[1]
            if (len(rows) != 2 or key != "declared_mib" or later < stamp or stage == "inflate"
                    or not (cap >> 20) < band <= 17):
                continue
            # This unverified header/footer value is rounded up. 17 means
            # strictly above 16 MiB with no finite upper bound.
            item["declared_mib_band"] = band
        failures.append(item)
    return failures


def response_counts(calls):
    """Only aggregate numeric data from completed responses, including HTTP errors."""
    groups = {}
    for item in calls.values():
        if "status" not in item:
            continue
        group = response_kind(item.get("mime", ""))
        counts = groups.setdefault(group, dict(count=0, bytes=0, largest=0, over_512k=0,
                                               over_2m=0, over_4m=0, statuses={}))
        status = item["status"]
        code = str(status) if 100 <= status <= 599 or status == 0 else "invalid"
        size = item["bytes"]
        counts["count"] += 1
        counts["bytes"] += size
        counts["largest"] = max(size, counts["largest"])
        counts["over_512k"] += int(size > 512 * 1024)
        counts["over_2m"] += int(size > 2 * 1024 * 1024)
        counts["over_4m"] += int(size > 4 * 1024 * 1024)
        counts["statuses"][code] = counts["statuses"].get(code, 0) + 1
    return groups


ASSET_FIELDS = ("loaded_js", "single_js_limit", "total_js_limit", "css_limit",
                "mime", "encoding", "integrity", "policy", "transport", "http",
                "total_limit", "images", "other", "js_bytes", "css_bytes", "asset_bytes")
ASSETS = re.compile(r"web-online: assets (\d+)((?: \d+){16})(?=\r?$)", re.M)
LATE_FIELDS = ("elements", "full_batches", "shared_limit", "request_denied", "inline_denied",
               "body_rejected", "prepared", "submitted", "dom_errors", "v8_exceptions")
DOM_SOURCE_FIELDS = ("console_error", "console_assert", "event", "timer_or_frame", "component",
                     "observer", "other", "unclassified")
DOM_REPLY_FIELDS = ("reply", "submitted_before", "submitted_here", "nodes", "dom_errors", "v8_exceptions")
WAIT_FIELDS = ("url", "css", "entropy", "canvas", "short", "pickup_us", "answer_us",
               "longest_us", "early", "inline")
JS_WAIT = re.compile(r"web-online: js-wait ([1-9][0-9]{0,19}) ([012])((?: (?:0|[1-9][0-9]{0,8})){10})")
WAIT_COST = re.compile(r"web-online: js-cost ([1-9][0-9]{0,19})(?: (?:0|[1-9][0-9]{0,19})){16}")
JS_DOM = re.compile(r"web-online: js-dom ([1-9][0-9]{0,19})((?: (?:0|[1-9][0-9]{0,9})){20})")
JS_LATE_KINDS = re.compile(
    r"web-online: js-late-kinds ([1-9][0-9]{0,19})((?: (?:0|[1-9][0-9]{0,9})){16}"
    r"(?:(?: (?:0|[1-9][0-9]{0,9})){2})?)")
JS_LATE = re.compile(r"web-online: js-late ([1-9][0-9]{0,19})((?: (?:0|[1-9][0-9]{0,9})){10})")
REQUEST_SCRIPT = (
    "fetch_calls", "xhr_sends", "request_constructors", "policy_rejected", "method_or_url_rejected",
    "header_rejected", "mime_rejected", "body_rejected", "size_rejected", "queue_limit",
    "body_reused", "queued", "xhr_open_rejected", "xhr_invalid_state", "load_errors",
    "error_event_errors", "message_errors", "ready_errors", "other_event_errors", "invalid_header",
)
REQUEST_NATIVE = (
    "get_received", "post_received", "local_get_queued", "cors_get_queued", "post_queued",
    "destination_rejected", "cancelled", "budget_rejected", "busy",
)
REQUEST_PROFILE = re.compile(
    r"web-online: requests-profile ([1-9][0-9]{0,19})((?: (?:0|[1-9][0-9]{0,9})){29})")
# Rejection classes only. No site-provided names, values, methods or paths.
REQUEST_HEADERS = ("accept", "range", "content_type", "language", "other")
POST_REFUSALS = ("incompatible_options", "invalid_destination", "cross_origin")
REQUEST_REFUSALS = re.compile(r"web-online: request-refusals ([1-9][0-9]{0,19}) ([1-9][0-9]{0,2})")
FIRST_HEADER = re.compile(r"web-online: request-first-header ([1-9][0-9]{0,19}) ([1-9][0-9]{0,2})")
HEADER_GROUPS = (None, "accept", "range", "content_type", "language", "client", "cache",
                 "request_metadata", "session", "device", "authorization", "cookie",
                 "routing", "content", "integrity", "other",
                 "trace", "client_platform", "client_metadata", "locale",
                 "graphql", "conditional", "privacy", "access_control",
                 "navigation", "request_options", "client_hints", "player")
HEADER_ERRORS = (None, "value", "field_count", "byte_count", "method", "blocked", "insecure", "missing_token")
POST_OUTCOMES = re.compile(
    r"web-online: post-outcomes ([1-9][0-9]{0,19})((?: (?:0|[1-9][0-9]{0,9})){5})")
POST_FIELDS = ("delivered_2xx", "delivered_other", "body_rejected", "policy_rejected", "transport_failed")
# Slots in browser/script/source.js. These denote sets of observed
# refusals, never types, per-codec event counts or successful playback.
MSE_REFUSALS = ("codec_path_disabled", "type_or_container", "webm_labels", "mp4_labels",
                "mp4_track_role")
DECODING_REFUSALS = ("key_system", "realtime", "mixed_containers", "audio_type",
                     "audio_parameters", "video_type", "frame_rate", "dimensions",
                     "color_or_layers", "codec_profile")
CODEC_REFUSALS = re.compile(r"web-online: codec-refusals ([1-9][0-9]{0,19}) ([1-9][0-9]{0,4})")
PLAYBACK_FIELDS = (
    "can_play_supported", "can_play_unsupported", "mse_supported", "mse_unsupported",
    "decoding_supported", "decoding_unsupported", "media_sources_created",
    "play_existing", "play_unavailable", "play_without_activation", "play_loading",
    "play_requested", "native_play_commands", "native_without_click",
    "native_deferred_mse", "native_surface_play",
)
PLAYBACK = re.compile(r"web-online: playback ([0-9]{1,20})((?: (?:0|[1-9][0-9]{0,9})){16})")
DECODER_FIELDS = (
    "target", "keys", "accepted", "live_pending", "loaded", "play_called", "playing",
    "waiting", "failed", "submitted", "run_frames", "run_media_ms", "run_wall_ms",
)
DECODER = re.compile(r"web-online: decoder ([1-9][0-9]{0,19})((?: (?:0|[1-9][0-9]{0,9})){13})")
PAGE_FAILURES = {"timeout", "capacity", "message", "engine", "entropy"}
MEDIA_FIELDS = ("video_elements", "selected_sources", "blob_sources", "mse_opens", "mse_appends",
                "mse_rejections", "mse_quota_errors", "mse_decode_errors", "mse_attached", "mse_indexed")
MEDIA = re.compile(r"web-online: media ([0-9]{1,20})((?: [0-9]{1,10}){10})")
V8_MEMORY = re.compile(r"web-online: v8 memory ([0-9]{1,20}) ([0-9]{1,20}) ([01])")
V8_REPLY = re.compile(r"web-online: v8 first-reply ([0-9]{1,20})")
V8_GROUP = re.compile(r"web-online: v8-group ([0-9]{1,20}) ([1-9][0-9]{0,19})")
V8_END = re.compile(
    r"web-online: v8-end ([0-6]) ([1-9][0-9]{0,19})((?: [0-9]{1,10}){16})"
    r"(?: stop ([1-7]) ([0-6]) ([0-3]) ([0-5]) ([0-5]) ([0-9]|[12][0-9]|3[01]))?"
    r"(?: reject ([1-9]|1[6-9]|2[0-6]))?")
STOP_STAGES = (None, "entry_guard", "image_install", "resume_frame", "process_state",
               "reported_status", "fault_sentinel", "cpu_exception")
FAULT_KINDS = (None, "invalid_opcode", "breakpoint_gate", "general_protection",
               "page_absent", "page_protection", "other")
FAULT_ACCESS = (None, "read", "write", "execute")
FAULT_ZONES = (None, "low_page", "below_stack", "stack_low", "stack", "other")
VM_EVENTS = ("mmap_no_memory", "mprotect_no_memory", "access_denied", "brk_refused", "mapping_exit")
EXIT_CLASSES = ("returned", "exit_125", "exit_139", "other", "exit_121", "exit_122", "exit_123")
V8_CALLBACKS = {"4": "heap_oom", "5": "non_heap_oom", "6": "fatal_error"}
WIRE_PHASES = ("waiting", "batch_delivered", "callback_pending", "callback_resumed", "done",
               "worker_invalid", "worker_capacity", "malformed", "request_rejected", "reply_rejected")
WIRE_CALLS = ("url", "css", "entropy", "canvas", "resolve", "load", "pause")
REJECTED_OPERATIONS = {
    1: "setup", 2: "text", 3: "json", 4: "dispatch", 5: "script", 6: "finish",
    7: "microtasks", 8: "filename", 9: "inspector", 16: "quality", 17: "message_port",
    18: "storage", 19: "visibility", 20: "resize", 21: "video_frame", 22: "media",
    23: "media_source", 24: "input", 25: "response", 26: "timers",
}
V8_STARTUP = [STARTED, "desktop: v8 direct image entered", COMMITTED + " (direct ORBIMG)"]
JS_ERRORS = re.compile(r"web-online: js-errors ([0-9]{1,20})((?: [0-9]{1,10}){6})")
JS_FIELDS = ("tag_limit", "byte_limit", "unavailable", "submitted", "dom_errors", "v8_exceptions")
JS_KINDS = re.compile(r"web-online: js-kinds ([0-9]{1,20})((?: [0-9]{1,10}){7})")
JS_MISSING = re.compile(r"web-online: js-missing ([0-9]{1,20})((?: [0-9]{1,10}){7})")
JS_API = re.compile(r"web-online: js-api ([0-9]{1,20})((?: (?:0|[1-9][0-9]{0,9})){2})")
JS_SOURCE = re.compile(r"web-online: js-source ([0-9]{1,20})((?: [0-4]){2})")
JS_RECEIVER = re.compile(r"web-online: js-receiver ([0-9]{1,20}) (0|[1-9][0-9]{0,2})")
JS_PROTOTYPE_SITE = re.compile(
    r"web-online: js-prototype-site ([0-9]{1,20})((?: (?:0|[1-9][0-9]{0,2})){4})")
JS_CANDIDATES = re.compile(r"web-online: js-candidates ([0-9]{1,20})((?: (?:0|[1-9][0-9]{0,2})){4})")
SOURCE_KINDS = (None, "inline_classic", "external_classic", "inline_module", "external_module")
JS_GLOBALS = re.compile(r"web-online: js-globals ([0-9]{1,20}) (0|[1-9][0-9]{0,19})")
MISSING_FIELDS = ("request_limit", "policy", "integrity", "transport", "http", "body", "other")
KIND_FIELDS = ("compile", "module", "reference", "type", "range", "syntax", "other")


def script_breakdown(log, script):
    """Match one numeric diagnostic to the initial publication of this document."""
    if script["status"] != "published":
        return None
    document = script["document"]
    counts = None
    for line in log.splitlines():
        if match := JS_ERRORS.fullmatch(line):
            if int(match[1]) != document:
                continue
            if counts is not None:
                return None
            values = [int(n) for n in match[2].split()]
            if any(n > 0xffff_ffff for n in values):
                return None
            counts = dict(zip(JS_FIELDS, values, strict=True))
        elif (event := SCRIPT.fullmatch(line)) and int(event[2]) == document:
            if not counts or event[3] != "published" or int(event[4]) != script["errors"]:
                return None
            # A missing fetch has its own error callback. It is not by
            # itself an exception or an admission failure.
            total = sum(counts[k] for k in ("tag_limit", "byte_limit", "dom_errors", "v8_exceptions"))
            if (counts["v8_exceptions"] <= counts["submitted"]
                    and min(total, 0xffff_ffff) == script["errors"]):
                return counts
            return None
    return None


def initial_record(log, document, name, pattern, after=JS_ERRORS):
    """Read one bounded record between its prerequisite and publication."""
    started = False
    record = None
    for line in log.splitlines():
        if (match := after.fullmatch(line)) and int(match[1]) == document:
            started = True
        elif (event := SCRIPT.fullmatch(line)) and int(event[2]) == document:
            return record if event[3] == "published" else None
        elif line.startswith(f"web-online: js-{name} {document} "):
            if not started or record is not None or not (match := pattern.fullmatch(line)):
                return None
            record = [int(n) for n in match[2].split()]
    return None


def histogram(log, document, total, name, pattern, fields):
    values = initial_record(log, document, name, pattern)
    if values and sum(values) == total and all(n <= 0xffff_ffff for n in values):
        return dict(zip(fields, values, strict=True))
    return None


def exception_kinds(log, document, total):
    return histogram(log, document, total, "kinds", JS_KINDS, KIND_FIELDS)


def api_receiver(log, document):
    """Decode only RECEIVER001 categories from the matching publication."""
    record = initial_record(log, document, "receiver", JS_RECEIVER, after=JS_SOURCE)
    if record is None:
        return None
    header = Path(__file__).parent / "fixtures" / "elf" / "v8-api-receiver.h"
    try:
        text = header.read_text(encoding="ascii")
    except (OSError, UnicodeError):
        return None
    rows = re.findall(r"static constexpr View (?:shapes|globals|members)\[\] = \{([^}]+)\};", text)
    names = re.findall(r'"([a-zA-Z_][a-zA-Z0-9_]{0,62})"', " ".join(rows))
    digest = hashlib.sha256(" ".join(names).encode("ascii")).hexdigest()
    if digest != "60dcb2c831becaf4e57d24cafca767f58a4ecfd7317ffce00b2e351b61b2c46c":
        return None
    code, = record
    return names[code] if code < len(names) else None


def api_candidates(log, document, names):
    """Only decode distinct APIMISS0001 interface IDs, with zero tail padding."""
    row = initial_record(log, document, "candidates", JS_CANDIDATES, after=JS_RECEIVER)
    if row is None:
        return None
    ids = [i for i in row if i]
    if ids != row[:len(ids)] or len(set(ids)) != len(ids) or any(i > 320 for i in ids):
        return None
    return [names[i - 1] for i in ids]


def prototype_site(log, document, names):
    """Decode PROTOSITE01 categories and a verified APICLUES001 name only."""
    row = initial_record(log, document, "prototype-site", JS_PROTOTYPE_SITE, after=JS_CANDIDATES)
    if row is None:
        return None
    access, binding, stop, member = row
    uses = ("unknown", "value", "member", "index", "assign", "prototype_copy",
            "object_create", "descriptor", "define_property", "inspect", "argument",
            "iteration", "return", "comparison")
    bindings = ("unknown", "parameter", "identifier", "property", "global_property",
                "indexed", "global_index", "call", "other")
    stops = ("unresolved", "syntax", "scope", "reused", "expression", "caller",
             "argument_slot", "filtered", "limit", "clipped_syntax")
    # PROTOREAD01 narrows an unresolved computed lookup, never a site
    # spelling or a property value. The last miss may be unrelated.
    # PROTOFILT01 only adds reasons, never a key in the member slot.
    reads = ("observer_inactive", "no_missing_read", "name_budget", "trace_budget",
             "last_name_unlisted", "stack_unavailable", "context_mismatch",
             "initializer_mismatch", "candidate_filtered",
             "present_after_install", "present_at_exception", "proxy_in_chain",
             "prototype_depth_limit", "presence_check_failed")
    if (access, binding, member) == (6, 6, 0) and 10 <= stop < 10 + len(reads):
        return dict(use=uses[6], binding=bindings[6], stop="expression", member=None,
                    computed_read=reads[stop - 10])
    if (access >= len(uses) or binding >= len(bindings) or stop >= len(stops)
            or member > len(names) or (member and access not in (2, 7, 8))):
        return None
    return dict(use=uses[access], binding=bindings[binding], stop=stops[stop],
                member=names[member - 1] if member else None)


def api_clues(log, document, kinds, submitted):
    """Report ordinals and a closed Web vocabulary. Never use a page-provided name."""
    clues = initial_record(log, document, "api", JS_API, after=JS_GLOBALS)
    if clues is None:
        return None
    # Optional browser metadata describes the submitted step. A called
    # function can originate elsewhere. Preserve old reports and discard
    # the whole pair if either slot disagrees with the worker's clues.
    sources = initial_record(log, document, "source", JS_SOURCE, after=JS_API)
    if sources is None or any(bool(c) != bool(s) for c, s in zip(clues, sources, strict=True)):
        sources = (0, 0)
    return decode_api_clues(clues, sources, kinds, submitted, (log, document))


def decode_api_clues(clues, sources, kinds, submitted, startup=None):
    """The only names allowed in either report come from the local fixed dictionary."""
    table = Path(__file__).parent / "fixtures" / "elf" / "v8-api-names.inc"
    try:
        names = re.findall(r'"([A-Za-z][A-Za-z0-9]{0,63})"', table.read_text(encoding="ascii"))
    except (OSError, UnicodeError):
        return None
    digest = hashlib.sha256(" ".join(names).encode("ascii")).hexdigest()
    if digest != "2bf57fd543bd4668c26432f1c00a7b30825dd4df8e2050092a34d974077039a8":
        return None
    actions = ("unknown", "undefined", "uninitialized", "read_undefined", "read_null",
               "write_undefined", "write_null", "call", "construct", "extends",
               "illegal_invocation", "convert")
    result = {}
    seen = set()
    for kind, word, source in zip(("reference", "type"), clues, sources, strict=True):
        if not kinds[kind]:
            if word:
                return None
            continue
        ordinal, op, name = word >> 16, (word >> 12) & 15, word & 4095
        if not (1 <= ordinal <= min(submitted, 65535)) or ordinal in seen:
            return None
        if op and ((op <= 2) != (kind == "reference") or op >= len(actions)):
            return None
        if name > len(names) or (name and op not in range(1, 9)):
            return None
        seen.add(ordinal)
        result[kind] = dict(script=ordinal, operation=actions[op], api=names[name - 1] if name else None)
        if source:
            result[kind]["source_kind"] = SOURCE_KINDS[source]
            if startup and kind == "type" and op == 3 and source in (1, 2):
                log, document = startup
                if receiver := api_receiver(log, document):
                    result[kind]["receiver"] = receiver
                    if name == 573 and receiver in ("short_identifier", "identifier"):
                        candidates = api_candidates(log, document, names)
                        if candidates is not None:
                            result[kind]["nearby_missing_globals"] = candidates
                            if not candidates and (site := prototype_site(log, document, names)):
                                result[kind]["prototype_site"] = site
    return result


def reference_globals(log, document, references):
    """Only local, versioned Web API names may be copied into a report."""
    values = initial_record(log, document, "globals", JS_GLOBALS, after=JS_KINDS)
    if values is None:
        return None
    return decode_reference_globals(values[0], references)


def decode_reference_globals(mask, references):
    if mask >= 1 << 64 or mask.bit_count() > references:
        return None
    header = Path(__file__).parent / "fixtures" / "elf" / "v8-globals.h"
    try:
        table = header.read_text(encoding="ascii")
    except (OSError, UnicodeError):
        return None
    keys = re.findall(r"^WEB_API\(([a-zA-Z][a-zA-Z0-9]{0,63})\)$", table, re.M)
    if len(keys) != 64 or len(set(keys)) != 64:
        return None
    return [key for bit, key in enumerate(keys) if mask & (1 << bit)]


def worker_sample(log):
    """Only fixed milestones and numeric values after the navigation response."""
    events = []
    result = dict(stops_after_start=0)
    for line in log.splitlines():
        if line in V8_STARTUP:
            events.append(line)
        elif STARTED in events and line.startswith(FAILED + " exit="):
            # Closing the previous page can also reap a worker. These
            # are observations in the window, not per-process exit codes.
            result["stops_after_start"] += 1
        elif match := V8_MEMORY.fullmatch(line):
            result.update(free_frames=int(match[1]), free_heap_bytes=int(match[2]),
                          memory_ok=match[3] == "1")
        elif match := V8_REPLY.fullmatch(line):
            result["first_reply_ms"] = int(match[1])
        elif events == V8_STARTUP and (match := SCRIPT.search(line)):
            # Never pair an earlier publication with a later worker.
            result.setdefault("document", int(match[2]))
    # A reply can be an intermediate browser callback. Only publication
    # of the initial script batch establishes that execution finished.
    result.update(started=events.count(V8_STARTUP[0]), entered=events.count(V8_STARTUP[1]),
                  replies=events.count(V8_STARTUP[2]), direct=events == V8_STARTUP)
    return result


def worker_group(log, document):
    lines = log.splitlines()
    bindings = [V8_GROUP.fullmatch(line) for line in lines
                if line.startswith(f"web-online: v8-group {document} ")]
    if len(bindings) != 1 or not bindings[0] or int(bindings[0][2]) >= 1 << 64:
        return None
    return bindings[0][2]


def classic_source_limit(log, group):
    """A larger terminal value requires exactly one matching channel grant."""
    if group is None:
        return None
    rows = [line for line in log.splitlines() if line.startswith(f"web-online: v8-classic {group} ")]
    if len(rows) == 1 and (hit := re.fullmatch(
            rf"web-online: v8-classic {group} (4194304|8388608|12582912)", rows[0])):
        return int(hit[1])
    return None


def terminal_worker(log, document):
    """Join one published document to its own last OBV1 exchange, never a prior worker."""
    lines = log.splitlines()
    if (group := worker_group(log, document)) is None:
        return None
    ends = [m for line in lines if (m := V8_END.fullmatch(line)) and m[2] == group]
    if len(ends) != 1:
        return None
    end = ends[0]
    values = [int(v) for v in end[3].split()]
    phase, seq, flushes, scripts, largest, late, late_max, errors, service, *calls = values
    if (max(values) > 0xffff_ffff or phase >= len(WIRE_PHASES) or not 1 <= flushes <= seq
            or scripts > 1024 or late > 1024 * (seq - 1) or errors > late
            or max(largest, late_max) > (classic_source_limit(log, group) or (8 << 20))
            or (not scripts and largest)
            or (not late and late_max) or sum(calls) > 256
            or (service == 0 and (any(calls) or phase in (2, 3)))
            or (service != 0 and (not 16 <= service <= 22 or not calls[service - 16]))):
        return None
    result = dict(exit=EXIT_CLASSES[int(end[1])], phase=WIRE_PHASES[phase], sequence=seq,
                  completed_flushes=flushes, frame_scripts=scripts, frame_largest=largest,
                  late_scripts_done=late, late_largest_done=late_max, late_exceptions=errors,
                  last_service=WIRE_CALLS[service - 16] if service else None,
                  callbacks=dict(zip(WIRE_CALLS, calls, strict=True)))
    if end[10] is not None:
        if end[4] is not None or phase != 5 or seq <= 1 or end[1] != "0":
            return None
        result["rejected_operation"] = REJECTED_OPERATIONS[int(end[10])]
    callback = V8_CALLBACKS.get(end[1])
    if callback and end[4] != "5":
        # A callback exits explicitly. No hardware fault, sentinel, partial
        # event, or older worker with exit 139 can establish that diagnosis.
        return None
    if end[4] is not None:
        stage, kind, access, target, stack, events = map(int, end.groups()[3:9])
        hardware = stage == 7
        paging = kind in (4, 5)
        if ((not callback and end[1] != "2") or bool(kind) != hardware or bool(stack) != hardware
                or bool(access) != paging or bool(target) != paging):
            return None
        result["stop"] = dict(
            stage=STOP_STAGES[stage], exception=FAULT_KINDS[kind], access=FAULT_ACCESS[access],
            target=FAULT_ZONES[target], stack=FAULT_ZONES[stack],
            vm_events=[name for i, name in enumerate(VM_EVENTS) if events & (1 << i)])
        if callback:
            result["stop"]["callback"] = callback
    return result


def callback_waits(log, document):
    """Validated startup-only aggregate in the same guest as the phase clocks."""
    lines = log.splitlines()
    for i in range(len(lines) - 1, 1, -1):
        if lines[i].startswith(("web-online: scripts ", "web-online: js-cost ")):
            return None
        if not lines[i].startswith("web-online: js-wait "):
            continue
        wait = JS_WAIT.fullmatch(lines[i])
        cost = WAIT_COST.fullmatch(lines[i - 1])
        scripts = SCRIPT.fullmatch(lines[i - 2])
        if (not wait or not cost or not scripts or wait[1] != str(document)
                or cost[1] != wait[1] or scripts[2] != wait[1] or scripts[3] != "published"):
            return None
        values = list(map(int, wait[3].split()))
        url, css, _, _, short, pickup, answer, longest, early, inline = values
        count, total = sum(values[:4]), pickup + answer
        if (count > 256 or short > url + css or early > short or inline > min(early, url)
                or (wait[2] != "2" and inline) or (wait[2] == "2" and early - inline > css)
                or (wait[2] == "0" and early) or not longest <= total <= longest * count
                or total > 120_000_000):
            return None
        return dict(mode=("control", "pulse", "inline_url")[int(wait[2])], **dict(zip(WAIT_FIELDS, values, strict=True)))
    return None


def late_dom_details(line, document, submitted, dom, exceptions):
    """Only completed late replies. A reply can cover zero, one or several sources."""
    sample = JS_DOM.fullmatch(line)
    if not sample or sample[1] != str(document):
        return {}
    numbers = list(map(int, sample[2].split()))
    first, last, sources = numbers[:6], numbers[6:12], numbers[12:]
    maximum = 0xffff_ffff
    if (max(numbers) > maximum or min(maximum, sum(sources)) != dom
            or first[0] > last[0]):
        return {}
    for reply, before, here, nodes, errors, thrown in (first, last):
        if (not reply or (reply == 1 and before) or not 3 <= nodes <= 12288
                or min(maximum, before + here) > submitted or thrown > here
                or not (errors or thrown) or errors > dom or thrown > exceptions):
            return {}
    if first[0] == last[0]:
        if first != last or first[4:] != [dom, exceptions]:
            return {}
    elif (min(maximum, first[1] + first[2]) > last[1]
          or min(maximum, first[4] + last[4]) > dom
          or min(maximum, first[5] + last[5]) > exceptions):
        return {}
    return dict(first_error_reply=dict(zip(DOM_REPLY_FIELDS, first, strict=True)),
                last_error_reply=dict(zip(DOM_REPLY_FIELDS, last, strict=True)),
                dom_sources=dict(zip(DOM_SOURCE_FIELDS, sources, strict=True)))


# LATETHROW01/02 expose only a category from this list. It is a hint about
# the value, without the actual name, message or a stack supplied by the site.
THROWN_KINDS = (
    None, "empty", "null_or_undefined", "string", "primitive", "object", "proxy",
    "error", "eval_error", "uri_error", "aggregate_error", "derived_error", "dom_exception",
    "hierarchy_request", "not_found", "not_supported", "invalid_state", "quota_exceeded",
    "security", "syntax", "invalid_character", "data_clone", "invalid_access", "abort", "network",
    "definition_limit", "storage_limit", "fragment_limit", "stylesheet_limit", "message_tasks",
    "message_queue", "clone_limit", "history_limit", "canvas_path", "socket_count", "socket_queue",
    "media_controls", "video_callbacks", "media_buffer", "random_bytes",
)


def late_exception(line, document, sample):
    """One fully described V8 batch, adjacent to the same document's DOM counters."""
    matched = JS_LATE_KINDS.fullmatch(line)
    if not matched or matched[1] != str(document) or "first_error_reply" not in sample:
        return None
    values = list(map(int, matched[2].split()))
    reply, before, here = values[:3]
    counts = values[3:10]
    total = sum(counts)
    first, last = sample["first_error_reply"], sample["last_error_reply"]
    if (max(values) > 0xffff_ffff or not 0 < total <= min(here, sample["v8_exceptions"])
            or not first["reply"] <= reply <= last["reply"]
            or before + here > sample["submitted"]):
        return None
    for edge in (first, last):
        if (edge["reply"] == reply and
                (edge["submitted_before"], edge["submitted_here"], edge["v8_exceptions"])
                != (before, here, total)):
            return None
    if reply != first["reply"] and (
            first["v8_exceptions"] or before < first["submitted_before"] + first["submitted_here"]):
        return None
    if reply == last["reply"]:
        if total != sample["v8_exceptions"]:
            return None
    elif (before + here > last["submitted_before"]
          or total + last["v8_exceptions"] > sample["v8_exceptions"]):
        return None
    kinds = dict(zip(KIND_FIELDS, counts, strict=True))
    names = decode_reference_globals(values[10] | values[11] << 32, kinds["reference"])
    codes, sources = values[12:14], values[14:16]
    if names is None or any(source >= len(SOURCE_KINDS) or bool(code) != bool(source)
                            for code, source in zip(codes, sources, strict=True)):
        return None
    hints = decode_api_clues(codes, sources, kinds, here)
    if hints is None:
        return None
    report = dict(reply=reply, submitted_before=before, submitted_here=here,
                  kinds=kinds, reference_globals=names, api_clues=hints)
    if len(values) == 18:
        code, source = values[16:]
        if code or source:
            ordinal, category = divmod(code, 1 << 16)
            if (not kinds["other"] or not 0 < ordinal <= here or source not in (1, 2)
                    or not 0 < category < len(THROWN_KINDS)
                    or any(value >> 16 == ordinal for value in codes)):
                return None
            report["first_other"] = dict(script=ordinal, source_kind=SOURCE_KINDS[source],
                                         category=THROWN_KINDS[category])
    return report


def late_script_state(log, document):
    """Read only an adjacent pair for the final page sample, never a stale reply."""
    lines = log.splitlines()
    for i in range(len(lines) - 1, 0, -1):
        if lines[i].startswith(("web-online: js-late ", "web-online: js-dom ",
                                "web-online: js-late-kinds ")):
            return None  # Another sample started without a complete page row.
        if not lines[i].startswith("web-online: page "):
            continue
        page = PAGE.fullmatch(lines[i])
        late = JS_LATE.fullmatch(lines[i - 1])
        if (not page or not late or late[1] != str(document) or page[2] != late[1]
                or page[3] == "document" or (i > 1 and lines[i - 2].startswith("web-online: js-late "))):
            return None
        values = list(map(int, late[2].split()))
        elements, full, _, _, _, _, _, submitted, dom, exceptions = values
        if (max(values) > 0xffff_ffff or elements > 32 or (full and elements != 32)
                or sum(values[2:7]) > elements or exceptions > submitted
                or min(full + dom + exceptions, 0xffff_ffff) > int(page.groups()[-1])):
            return None
        result = dict(zip(LATE_FIELDS, values, strict=True))
        if i >= 2 and (i == 2 or not lines[i - 3].startswith(("web-online: js-dom ",
                                                              "web-online: js-late "))):
            result.update(late_dom_details(lines[i - 2], document, submitted, dom, exceptions))
            if (i >= 3 and (i == 3 or not lines[i - 4].startswith("web-online: js-late-kinds "))
                    and (report := late_exception(lines[i - 3], document, result))):
                result["first_exception_reply"] = report
        return result
    return None


def request_state(log, document):
    """Last complete document sample. Admission is not a successful response."""
    if not 0 < document <= 0xffff_ffff_ffff_ffff:
        return None
    prefix = f"web-online: requests-profile {document}"
    for line in reversed(log.splitlines()):
        if not line.startswith(prefix) or line[len(prefix):len(prefix)+1].isdigit():
            continue
        if not (match := REQUEST_PROFILE.fullmatch(line)):
            return None
        values = list(map(int, match[2].split()))
        script, native = values[:20], values[20:]
        get, post, local, cross, sent = native[:5]
        ceiling = 0xffff_ffff
        if (max(values) > ceiling or min(ceiling, local + cross) > get or sent > post
                or min(ceiling, sum(native[2:])) != min(ceiling, get + post)):
            return None
        return dict(script=dict(zip(REQUEST_SCRIPT, script, strict=True)),
                    native=dict(zip(REQUEST_NATIVE, native, strict=True)))
    return None


def post_outcomes(log, document):
    """Only count real outcomes preceded by enough admissions in this document."""
    prefix = f"web-online: post-outcomes {document}"
    if prefix not in log or not 0 < document <= 0xffff_ffff_ffff_ffff:
        return None
    counts = f"web-online: requests-profile {document}"
    last = [0] * len(POST_FIELDS)
    rows = admitted = 0
    for line in log.splitlines():
        if line.startswith(counts) and not line[len(counts):len(counts) + 1].isdigit():
            if not (profile := request_state(line, document)):
                return None
            current = profile["native"]["post_queued"]
            if current < admitted:
                return None
            admitted = current
        if not line.startswith(prefix) or line[len(prefix):len(prefix) + 1].isdigit():
            continue
        if rows >= 32 or not (match := POST_OUTCOMES.fullmatch(line)):
            return None
        values = list(map(int, match[2].split()))
        if (values == last or max(values) > 0xffff_ffff or min(sum(values), 0xffff_ffff) > admitted
                or any(a > b for a, b in zip(last, values, strict=True))):
            return None
        rows += 1
        last = values
    return dict(zip(POST_FIELDS, last, strict=True)) if rows else None


def header_detail(code, mask):
    """A fixed code must refine a matching bit, never a native outcome."""
    kind, reason = divmod(code, 8)
    if not (0 < kind < len(HEADER_GROUPS) and mask & (1 << (min(kind, 5) - 1))):
        return None
    allowed = ((1, 4) if kind == 2 else (4,) if kind == 3 else
               (1, 2, 3) if kind < 8 else (1, 2, 3, 4, 5, 6, 7) if kind == 10 else (5,))
    if reason in allowed:
        detail = "missing_value" if (kind, reason) == (10, 4) else HEADER_ERRORS[reason]
        return dict(group=HEADER_GROUPS[kind], reason=detail)
    return None


def request_refusals(log, document):
    """Validate each optional mask against the counts already visible in this document."""
    if not 0 < document <= 0xffff_ffff_ffff_ffff:
        return None
    prefix = f"web-online: request-refusals {document}"
    if prefix not in log:
        return None
    counts = f"web-online: requests-profile {document}"
    first_prefix = f"web-online: request-first-header {document}"
    seen = 0
    limits = first = None
    first_sample = carrier = had_rejection = False
    for line in log.splitlines():
        if line.startswith(first_prefix) and not line[len(first_prefix):len(first_prefix) + 1].isdigit():
            # Adjacent to the first header bit and backed by the first
            # count snapshot. A bad optional detail leaves the old mask intact.
            if first is None and carrier and (match := FIRST_HEADER.fullmatch(line)):
                first = header_detail(int(match[2]), seen) or False
            else:
                first = False
        carrier = False
        if line.startswith(counts) and not line[len(counts):len(counts) + 1].isdigit():
            if not (profile := request_state(line, document)):
                return None
            script, native = profile["script"], profile["native"]
            denied = script["header_rejected"]
            first_sample = (not had_rejection and
                            0 < denied <= min(script["request_constructors"], script["fetch_calls"]))
            had_rejection |= bool(denied)
            post = native["post_received"]
            if post < 0xffff_ffff:
                post -= native["post_queued"]
            limits = (min(script["header_rejected"], script["request_constructors"]),
                      min(post, native["destination_rejected"]))
            if (seen & 31).bit_count() > limits[0] or (seen >> 5).bit_count() > limits[1]:
                return None
            continue
        if not line.startswith(prefix) or line[len(prefix):len(prefix) + 1].isdigit():
            continue
        if not limits or not (match := REQUEST_REFUSALS.fullmatch(line)):
            return None
        mask = int(match[2])
        if (mask > 255 or seen == mask or seen & mask != seen
                or (mask & 31).bit_count() > limits[0] or (mask >> 5).bit_count() > limits[1]):
            return None
        carrier = first_sample and not seen & 31 and bool(mask & 31)
        seen = mask
    if seen:
        result = dict(headers=[label for i, label in enumerate(REQUEST_HEADERS) if seen & (1 << i)],
                      post=[label for i, label in enumerate(POST_REFUSALS, 5) if seen & (1 << i)])
        if first:
            result["first_header"] = first
        return result
    return None


def codec_refusals(log, document, playback):
    """Only publish a monotone, bounded mask consistent with the observed negative counts."""
    if not playback or not 0 < document <= 0xffff_ffff_ffff_ffff:
        return None
    prefix = f"web-online: codec-refusals {document}"
    seen = 0
    for line in log.splitlines():
        if not line.startswith(prefix) or line[len(prefix):len(prefix) + 1].isdigit():
            continue
        if not (match := CODEC_REFUSALS.fullmatch(line)):
            return None
        mask = int(match[2])
        if mask >= 1 << 15 or seen == mask or seen & mask != seen:
            return None
        seen = mask
    if not seen:
        return None
    offset = len(MSE_REFUSALS)
    mse = [label for bit, label in enumerate(MSE_REFUSALS) if seen & (1 << bit)]
    query = [label for bit, label in enumerate(DECODING_REFUSALS, offset) if seen & (1 << bit)]
    if len(mse) > playback["mse_unsupported"] or len(query) > playback["decoding_unsupported"]:
        return None
    return {"mse": mse, "decoding_info": query}


def playback_state(log, document):
    """The client can report feature probes. Only native counts describe accepted controls."""
    for line in reversed(log.splitlines()):
        if not line.startswith(f"web-online: playback {document} "):
            continue
        if not (match := PLAYBACK.fullmatch(line)):
            return None
        counts = list(map(int, match[2].split()))
        commands, denied, deferred, started = counts[-4:]
        if (max(counts) > 0xffff_ffff or
                min(0xffff_ffff, denied + max(deferred, started)) > commands):
            return None
        return dict(zip(PLAYBACK_FIELDS, counts, strict=True))
    return None


def decoder_state(log, document):
    """Use only a native, complete snapshot for this document. Never add different runs."""
    for line in reversed(log.splitlines()):
        if not line.startswith(f"web-online: decoder {document} "):
            continue
        if not (match := DECODER.fullmatch(line)) or int(match[1]) >= 1 << 64:
            return None
        values = list(map(int, match[2].split()))
        target, keys, accepted, live, loaded, started, playing, _, _, total, run, media, wall = values
        if (max(values) > 0xffff_ffff or target > 3 or accepted > keys or max(values[3:9]) > 1
                or live + loaded > 1 or (not loaded and any(values[5:]))
                or (target == 1 and (not loaded or playing)) or (target >= 2 and (loaded or live))
                or run > total or (run and not started) or (run < 2 and (media or wall))
                or wall < run - 1):
            return None
        return dict(zip(DECODER_FIELDS, values, strict=True))
    return None


def media_state(log, document):
    """Only numeric browser state for this document. Frame submissions are separate."""
    for line in reversed(log.splitlines()):
        if not line.startswith(f"web-online: media {document} "):
            continue
        if not (match := MEDIA.fullmatch(line)):
            return None
        counts = [int(value) for value in match[2].split()]
        if (max(counts) <= 0xffff_ffff and counts[2] <= counts[1] <= counts[0]
                and counts[9] <= counts[8] <= 1):
            return dict(zip(MEDIA_FIELDS, counts, strict=True))
        return None
    return None


def diagnostics(log, navigation=None):
    """Report only aggregate counters and numeric states from this navigation."""
    calls = timings(log)
    start = calls.get(navigation, {}).get("start_us")
    if navigation is not None:
        marker = next((m for m in REPLY.finditer(log) if int(m[1]) == navigation), None)
        log = log[marker.end():] if marker else ""
    # The snapshot is taken after page transfer. It can contain a poster or
    # preview. Even moving samples cannot prove that a given title played.
    view = presentation(log, start)
    rows = view["pages"]
    result = dict(requests=len(calls),
                  replies=sum("status" in item for item in calls.values()),
                  errors=sum("error" in item for item in calls.values()),
                  cycles=log.count("gui stats updates_per_s="),
                  v8=worker_sample(log))
    completed = [item for item in calls.values() if 200 <= item.get("status", 0) < 300]
    result["overlap"] = overlap(completed)
    result["body_overlap"] = overlap(completed, "first_body_us")
    result["videos"] = view["videos"][:8]
    if view["scripts"]:
        script = view["scripts"][-1]
        result["script_sample"] = script
        if limit := classic_source_limit(log, worker_group(log, script["document"])):
            result["v8"]["classic_source_limit"] = limit
        if counts := script_breakdown(log, script):
            result["script_breakdown"] = counts
            document = script["document"]
            if missing := histogram(log, document, counts["unavailable"], "missing",
                                    JS_MISSING, MISSING_FIELDS):
                result["missing_scripts"] = missing
            if kinds := exception_kinds(log, document, counts["v8_exceptions"]):
                result["v8_exception_kinds"] = kinds
                names = reference_globals(log, document, kinds["reference"])
                if names is not None:
                    result["v8_reference_globals"] = names
                    clues = api_clues(log, document, kinds, counts["submitted"])
                    if clues is not None:
                        result["v8_api_clues"] = clues
    if failures := transport_counts(calls):
        result["transport_errors"] = failures
        if "SCRIPT_SIZE" in failures and (limits := script_overflows(log, calls)):
            result["script_overflows"] = limits
    if groups := response_counts(calls):
        result["responses"] = groups
    # Only instrumented engines provide phase clocks. An empty profile
    # from a V8 worker is not evidence that script execution took zero time.
    for cost in reversed(script_profiles(log)):
        if view["scripts"] and cost["document"] != view["scripts"][-1]["document"]:
            continue
        if any(phase["calls"] for phase in cost["phases"].values()):
            result["script_cost"] = cost
            if (waits := callback_waits(log, cost["document"])) is not None:
                cost["callback_waits"] = waits
        break
    if rows:
        for row in reversed(rows):
            if row["state"] == "document" and row["document"] == rows[-1]["document"]:
                result["document_sample"] = row
                break
        result["page_sample"] = rows[-1]
        if (rows[-1]["state"] in PAGE_FAILURES
                and view["scripts"] and view["scripts"][-1]["status"] == "published"
                and view["scripts"][-1]["document"] == rows[-1]["document"]
                and (terminal := terminal_worker(log, rows[-1]["document"]))):
            result["v8_terminal"] = terminal
        if (view["scripts"] and view["scripts"][-1]["status"] == "published"
                and view["scripts"][-1]["document"] == rows[-1]["document"]
                and (late := late_script_state(log, rows[-1]["document"]))):
            result["late_scripts"] = late
        if media := media_state(log, rows[-1]["document"]):
            result["media"] = media
        if decoder := decoder_state(log, rows[-1]["document"]):
            result["decoder"] = decoder
        if playback := playback_state(log, rows[-1]["document"]):
            result["playback"] = playback
        if profile := request_state(log, rows[-1]["document"]):
            result["request_profile"] = profile
            if outcomes := post_outcomes(log, rows[-1]["document"]):
                profile["post_outcomes"] = outcomes
            if reasons := request_refusals(log, rows[-1]["document"]):
                result["request_refusals"] = reasons
            if denials := codec_refusals(log, rows[-1]["document"], result.get("playback")):
                result["codec_refusals"] = denials
        for doc, data in reversed(ASSETS.findall(log)):
            if int(doc) == rows[-1]["document"]:
                result["assets"] = dict(zip(ASSET_FIELDS, map(int, data.split())))
                break
    return result


def settlement(report, sample):
    """Completion of the first JS batch, independently of transfer status.

    A numeric document snapshot may precede script publication. Never treat
    receipt of a 2xx, stylesheet or empty initial DOM as a successful script.
    """
    if report["result"] != "html":
        return "not_html"
    page = sample.get("page_sample")
    script = sample.get("script_sample")
    doc = sample.get("document_sample")
    if not page or (doc and page["document"] != doc["document"]):
        return None
    if page["state"] in PAGE_FAILURES:
        return "document_failed"
    if not script or page["document"] != script["document"] or page["state"] == "document":
        return None
    if script["status"] == "failed":
        return "script_failed"
    if script["errors"] or page["errors"]:
        return "published_with_errors"
    return "published"


def guest_log(serial):
    whole = serial.read_text(errors="replace")
    if "PANIC:" in whole or "Exception Type" in whole or whole.count("UEFI entry reached") != 1:
        raise RuntimeError("guest stopped during document observation")
    return whole


def wait_for_sample(serial, offset, report, seconds):
    # The previous navigation's JS may have still been active during address
    # entry. Only use rows logged after this top-level HTML response.
    started = time.monotonic()
    while True:
        whole = guest_log(serial)
        sample = diagnostics(whole[offset:], report.get("ticket"))
        status = settlement(report, sample)
        elapsed = time.monotonic() - started
        if status or elapsed >= seconds:
            # The runtime is pinned once at boot, before the navigation offset.
            sample["v8"]["pinned"] = whole[:offset].splitlines().count(PINNED + " (direct ORBIMG)") == 1
            report["sample"] = sample
            report["settle"] = {
                "status": status or ("timeout" if seconds else "not_requested"),
                "limit_s": seconds,
                "observed_ms": round(elapsed * 1000, 2),
            }
            return
        time.sleep(min(.12, seconds - elapsed))


def try_native_play(serial, offset, report, started, seconds, play):
    """Allow autoplay to run first. Submit at most one trusted shortcut, never a page click."""
    if not native_document(report):
        return
    document = report["sample"]["script_sample"]["document"]
    for tick in range(min(8, seconds // 2), seconds - 3):
        time.sleep(max(0, started + tick - time.monotonic()))
        sample = diagnostics(guest_log(serial)[offset:], report["ticket"])
        page = sample.get("page_sample", {})
        script = sample.get("script_sample", {})
        worker = sample["v8"]
        if (not worker["direct"] or worker.get("document") != document
                or page.get("document") != document or script.get("document") != document
                or script.get("status") != "published" or page["state"] in PAGE_FAILURES):
            return
        d = sample.get("decoder")
        if d is None:
            continue
        if d["keys"] or d["play_called"] or d["playing"] or d["failed"] or d["live_pending"]:
            return
        if d["target"]:
            elapsed = time.monotonic() - started
            if elapsed > seconds - 3:
                return
            play("ctrl", "shift", "u")
            return dict(target=("video", "live", "media_source")[d["target"] - 1],
                        sent_after_ms=round(elapsed * 1000, 2))


def observe_after_publication(serial, offset, report, seconds, play=None, *, watch=None):
    """Keep initial JS verdicts immutable. The optional native Play is inside the deadline."""
    if not seconds or report["settle"]["status"] not in ("published", "published_with_errors"):
        return
    document = report["sample"]["script_sample"]["document"]
    started = time.monotonic()
    control = button = None
    if watch is not None:
        from web_watch_button import attempt
        def fresh():
            return diagnostics(guest_log(serial)[offset:], report["ticket"])
        button = attempt(*watch, report, fresh, started, seconds)
    elif play is not None:
        control = try_native_play(serial, offset, report, started, seconds, play)
    if watch is not None or play is not None:
        time.sleep(max(0, started + seconds - time.monotonic()))
    else:
        time.sleep(seconds)
    log = guest_log(serial)[offset:]
    elapsed = time.monotonic() - started
    latest = diagnostics(log, report["ticket"])
    after = dict(document=document, window_s=seconds, observed_ms=round(elapsed * 1000, 2))
    if button is not None:
        after["watch_button"] = button
    elif control:
        after["play_key"] = control
    report["after_publication"] = after
    page = latest.get("page_sample")
    script = latest.get("script_sample")
    if not page or not script:
        after["status"] = "missing"
    elif page["document"] != document or script["document"] != document:
        after["status"] = "document_changed"
    else:
        after["status"] = "observed"
        after["sample"] = {key: latest[key] for key in (
            "requests", "replies", "errors", "cycles", "responses", "assets", "page_sample",
            "transport_errors", "script_overflows", "v8_terminal", "late_scripts", "media",
            "playback", "request_profile", "request_refusals", "codec_refusals", "decoder", "videos")
                           if key in latest}


def script_play_stage(p):
    """Classify the furthest observed script stage separately from native input."""
    if p is None:
        return "no_counters"
    if p["native_surface_play"]:
        return "surface_called"
    if p["native_deferred_mse"]:
        return "mse_deferred"
    if p["native_play_commands"] > p["native_without_click"]:
        return "native_received"
    if p["native_without_click"]:
        return "native_denied"
    if p["play_requested"]:
        return "command_not_observed"
    if p["play_without_activation"]:
        return "autoplay_denied"
    if p["play_loading"]:
        return "loading"
    if p["play_unavailable"]:
        return "unavailable"
    if p["play_existing"]:
        return "already_pending_or_playing"
    return "no_request"


def play_check(report):
    """Frame evidence must come from the current native surface, never a script counter."""
    after = report.get("after_publication", {})
    if after.get("status") != "observed":
        return dict(status="document_changed" if after.get("status") == "document_changed"
                    else "unobserved")
    sample = after["sample"]
    script = script_play_stage(sample.get("playback"))
    d = sample.get("decoder")
    if sample["page_sample"]["state"] in PAGE_FAILURES:
        status = "document_failed"
    elif not d:
        status = "no_decoder_sample"
    elif "play_key" in after and d["keys"] != 1:
        status = "key_unconfirmed"
    elif "play_key" in after and d["accepted"] != 1:
        status = "key_declined"
    elif d["failed"]:
        status = "decoder_error"
    elif d["live_pending"]:
        status = "awaiting_live"
    elif not d["play_called"]:
        queued = (d["accepted"] or script == "mse_deferred") and sample.get("media", {}).get("mse_attached")
        status = "awaiting_mse" if queued else "no_start"
    elif "play_key" not in after and (d["keys"] or script not in {"native_received", "surface_called"}):
        status = "start_unattributed"
    elif d["run_frames"] >= 3 and min(d["run_media_ms"], d["run_wall_ms"]) >= 100:
        status = "advancing"
    elif d["waiting"]:
        status = "waiting"
    elif d["run_frames"]:
        status = "insufficient_motion"
    else:
        status = "no_playing_frames"
    return dict(status=status, script=script)


def play_observed(report, level):
    """An explicit policy refusal establishes a request only. It never proves playback."""
    check = report["play_check"]
    if level == "frames":
        return check["status"] == "advancing"
    return check["status"] != "document_failed" and check.get("script") in {
        "surface_called", "mse_deferred", "native_received", "native_denied", "autoplay_denied",
    }


def native_document(report):
    """Allow the native shortcut only for the pinned worker of the current document."""
    sample = report.get("sample", {})
    worker = sample.get("v8", {})
    return (report["result"] == "html" and worker.get("pinned", False)
            and worker.get("direct", False) and worker.get("memory_ok") is not False
            and worker.get("document") is not None
            and worker["document"] == sample.get("script_sample", {}).get("document"))


def scripts_published(report):
    """Require one native worker and an error-free publication for this page."""
    return native_document(report) and settlement(report, report["sample"]) == "published"


def address_keys(host, path):
    keys = {".": ("dot",), "/": ("slash",), ":": ("shift", "semicolon"),
            "?": ("shift", "slash"), "=": ("equal",)}
    for c in f"https://{host}{path}":
        yield ("shift", c.lower()) if c.isupper() else keys.get(c, (c,))


def observe(log, host, previous, since, sent, now):
    """Track only the first request to this host after the address was submitted."""
    ticket = next((int(n) for n, origin in START.findall(log)
                   if origin == host and int(n) not in previous), None)
    if ticket is None:
        return since, None
    row = timings(log)[ticket]
    if since is None:
        since = now
    result = dict(ticket=ticket, origin=host, submit_ms=round((now - sent) * 1000, 2),
                  observed_ms=round((now - since) * 1000, 2) if now > since else None)
    if "error" in row:
        # Only this specific diagnostic maps to a CONNECT 403 from the transport.
        if transport_code(row["error"]) == "PROXY_CONNECT_403":
            result.update(result="proxy_denied", connect_status=403)
        else:
            result["result"] = "network_error"
    elif "status" in row:
        status = row["status"]
        valid = (200 <= status < 300 and row["bytes"] > 0 and
                 row.get("mime", "").split(";", 1)[0] in ("text/html", "application/xhtml+xml"))
        result.update(result="html" if valid else "http_response",
                      status=status, bytes=row["bytes"])
        if "end_to_end_ms" in row:
            result["guest_transfer_ms"] = row["end_to_end_ms"]
    else:
        return since, None
    return since, result


def probe(qmp, out, root, verifier, args, open_browser):
    from gui_fixture import actions, gui
    serial = root / "serial.log"
    key, handset = open_browser(qmp, out, root, verifier, args.phone)
    _, _, capture, _ = actions(qmp, out, root, verifier, "online")
    reports = []
    for i, (host, path, page) in enumerate(plan(args.origin_site, args.watch_pages)):
        if i:
            key("ctrl", "l")
            gui["wait_for_gui_cycles"](serial, 1)
        for pos, codes in enumerate(address_keys(host, path), 1):
            key(*codes)
            # A busy guest may consume fewer than six characters per second.
            # Pace the second navigation against guest cycles, not host time.
            if i and pos % 6 == 0:
                gui["wait_for_gui_cycles"](serial, 1)
        gui["wait_for_gui_cycles"](serial, 1)
        before = serial.read_text(errors="replace")
        previous = set(timings(before))
        sent = time.monotonic()
        qmp.call("send-key", keys=[dict(type="qcode", data="ret")], **{"hold-time": 55})
        since = None
        while True:
            log = serial.read_text(errors="replace")
            if "PANIC:" in log or "Exception Type" in log or log.count("UEFI entry reached") != 1:
                raise RuntimeError("guest stopped during origin check")
            now = time.monotonic()
            since, report = observe(log, host, previous, since, sent, now)
            if report:
                break
            if now - sent > args.seconds:
                report = dict(origin=host, result="timeout" if since else "not_submitted",
                              submit_ms=round((now - sent) * 1000, 2))
                break
            time.sleep(.01)
        report.update(page=page, opened_after_navigation=bool(i),
                      guest=dict(SCRIPT_GUEST, accelerator=args.cpu_accelerator))
        reports.append(report)
        # Keep the transfer result even if the compositor stalls on the page.
        (out / "origins.json").write_text(json.dumps(reports, indent=2) + "\n")
        if args.settle_seconds:
            wait_for_sample(serial, len(before), report, args.settle_seconds)
            (out / "origins.json").write_text(json.dumps(reports, indent=2) + "\n")
            if args.observe_after:
                observe_after_publication(serial, len(before), report, args.observe_after,
                                          key if args.check_playback == "frames" else None,
                                          watch=(qmp, root) if getattr(args, "watch_button", False) else None)
                if args.check_playback:
                    report["play_check"] = play_check(report)
                (out / "origins.json").write_text(json.dumps(reports, indent=2) + "\n")
        name = host.split(".")[1]
        if handset:
            handset.settle(2)
            handset.frame(f"online-{name}")
        else:
            capture(name)
        if not args.settle_seconds:
            wait_for_sample(serial, len(before), report, 0)
        # No arbitrary guest errors, paths, headers, keys or response bodies.
        print("BROWSER_ONLINE_ORIGIN", json.dumps(report, sort_keys=True), flush=True)
        (out / "origins.json").write_text(json.dumps(reports, indent=2) + "\n")
    if not all(r["result"] == "html" for r in reports):
        raise RuntimeError("not all origins returned HTML, see origins.json")
    print("BROWSER_ONLINE_ORIGINS_HTML_PASS", flush=True)
    if args.scripts:
        if not all(scripts_published(r) for r in reports):
            raise RuntimeError("missing error-free initial V8 publication, see origins.json")
        print("BROWSER_ONLINE_ORIGINS_SCRIPT_PASS", flush=True)
    if args.check_playback:
        if not all(play_observed(r, args.check_playback) for r in reports):
            raise RuntimeError(f"missing Play {args.check_playback} observation, see origins.json")
        print(f"BROWSER_ONLINE_PLAY_{args.check_playback.upper()}_OBSERVED", flush=True)
