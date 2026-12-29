#!/usr/bin/env python3
"""Probe Debian Chromium or Yandex Browser on Orbita's private Wayland display.

Use the test-kit EFI and a commands disk containing the selected command in /pkg.
Targets are about:blank and a fixed, opt-in offline HTML document. No
network adapter, external URL or supplied user profile is used. A version
string, a started job and an empty window all fail the window test.
"""
import json
from pathlib import Path
import re
import runpy
import shutil
import struct
import subprocess
import time

import chromium_document as document
from window_read import file_read
from gui_fixture import actions, arguments, changed, gui, run, touch


commands = runpy.run_path(str(Path(__file__).with_name("qemu-linux-commands.py")))
wayland = runpy.run_path(str(Path(__file__).with_name("qemu-wayland-window.py")))
BROWSERS = {"chromium": "chromium", "yandex": "yandex_browser"}
LAUNCH = ("bg --window chromium --ozone-platform=wayland --window-size=960,600 "
          "--enable-logging=stderr about:blank")
OPEN = "desktop: native window opened wayland pid="
EXIT = "desktop job wayland exit="
MAPPED = wayland["MAPPED"].replace(wayland["NAME"], "chromium")
FATAL = (*gui["GUEST_FAILURES"], "kernel fault", "unowned frame", "[app] elf:",
         "desktop: load elf ", "/pkg/elf.orbpkg", "desktop: load browser ", "linux: Telegram ")
JOB = re.compile(r"^desktop job (wayland exit=(-?\d+) slices=(\d+) pid=(\d+) "
                 r"ap_ticks=\d+ ap_calls=\d+)\r?$", re.M)
STATS = re.compile(r"^linux: Wayland (first|running|stop) elapsed_ms=(\d+) calls=(\d+) "
                   r"timers=(\d+) enosys=(\d+) clients=(\d+) protocol_errors=(\d+) "
                   r"frames=(\d+) releases=(\d+) notices=\d+ last=[^\r\n]*\r?$", re.M)
# Never export arbitrary Wayland diagnostics. Only map literal, constant
# rejection reasons of the private display to public test categories.
DISPLAY_ERRORS = {
    "missing shared file": "shm_file",
    "invalid shared pool extent": "shm_pool_extent",
    "unsupported shared buffer geometry or format": "shm_geometry",
    "shared buffer crosses pool": "shm_pool_bounds",
    "shared buffer no longer backed": "shm_backing",
    "buffer has no readable shared mapping": "shm_local_range",
    "buffer still mapped by another process": "shm_peer_required",
    "buffer has no complete readable shared mapping": "shm_peer_range",
    "missing committed shared file": "shm_missing_data",
    "invalid xdg window bounds": "xdg_bounds",
    "invalid damage span": "damage",
}
RUNTIME_ERRORS = {
    "cannot resume ": "context_resume",
    "invalid signal frame ": "signal_frame",
    "invalid frame data": "frame_validation",
    "brk reservation": "memory_reservation",
    "stack setup ": "initial_stack",
    "interpreter ": "interpreter_load",
    "cannot open Wayland window": "window_creation",
}


def redirect(path, name):
    """Read one bounded shell result from the fixture's fresh 32 MiB ORBFS1.

    Only the three fixed files in /home/user on the disposable disk are
    accessible. Follow allocated blocks as in orbita-fs/src/diskfs/read.rs.
    A partial commit can be retried while QEMU still owns the volume.
    """
    if name not in ("version", "launch", "reason"):
        raise ValueError("unexpected shell result")
    with path.open("rb") as f:
        head = f.read(36)
        if len(head) != 36:
            return None
        magic, version, sectors, inodes, start, table_at, first, checksum = struct.unpack("<8s7I", head)
        if ((magic, version, sectors, inodes) != (b"ORBFS1\0\0", 1, 32 * 2048, 1024)
                or start != 1 or table_at != 1 + sectors // 4096
                or first != table_at + inodes // 4 or checksum != sum(head[:32])):
            return None
        # A bitmap bit is clear for an allocated sector. Four inodes per
        # sector, each with a 56-byte name and a parent inode index.
        f.seek(512)
        bitmap = f.read(sectors // 8)
        table = f.read(inodes * 128)
        if (len(bitmap) != sectors // 8 or len(table) != inodes * 128
                or struct.unpack_from("<III56sII", table) != (1, 0, 0, b"/".ljust(56, b"\0"), 1, 0)):
            return None
        parent = 0
        for component, kind in ((b"home", 1), (b"user", 1), (name.encode(), 0)):
            found = []
            for idx in range(1, inodes):
                valid, size, block, key, mode, owner = struct.unpack_from("<III56sII", table, idx * 128)
                if valid == 1 and owner == parent and key.rstrip(b"\0") == component:
                    found.append((idx, mode, size, block))
            if len(found) != 1 or found[0][1] != kind:
                return None
            parent, _, length, block = found[0]
        if not 0 < length <= 4096:
            return None
        data = bytearray()
        while len(data) < length:
            if not first <= block < sectors or bitmap[block // 8] & (1 << (block % 8)):
                return None
            f.seek(block * 512)
            sector = f.read(512)
            if len(sector) != 512:
                return None
            block, = struct.unpack_from("<Q", sector)
            data.extend(sector[8:])
        return bytes(data[:length]) if block == 0 else None


def diagnostic(log, data, details=None):
    """Return only a fixed category from the matching job's untrusted stderr."""
    jobs = list(JOB.finditer(log))
    lines = data.splitlines()
    if (len(jobs) != 1 or int(jobs[0][2]) == 0 or not 1 < len(lines) <= 9
            or lines[-1] != jobs[0][1].encode() or not all(s.startswith(b"stderr  ") for s in lines[:-1])):
        return None
    # Do not publish paths, URLs, credentials or other application text.
    patterns = (
        ("proc_task", rb"thread_helpers\.cc.*(?:fstat_ret|task_stat|no such file)"),
        ("proc_fd_list", rb"\bproc_util\.cc\b.{0,160}\bproc_self_fd\b"),
        ("proc_fd_stat", rb"\bproc_util\.cc\b.{0,160}\bstat_res\b"),
        ("proc_inspection", rb"\bproc_util\.cc\b"),
        ("sandbox_capabilities", rb"\bsandbox_linux\.cc\b.{0,160}\bCredentials::SetCapabilities\("),
        ("cpuinfo", rb"content/app/.*failed to initialize cpuinfo\b"),
        ("drm_render_node", rb"drm_render_node_path_finder\.cc.*"
                            rb"(?:not a directory|no such file|not found)"),
        ("sandbox_unavailable", rb"no usable sandbox|setuid_sandbox_host\.cc|suid sandbox helper"),
        ("namespace_error", rb"failed to move to new namespace|creating.*namespace failed"),
        ("icu_data", rb"icu_util\.cc|icudtl\.dat|icu data"),
        ("resource_pack", rb"resource_bundle\.cc|resources\.pak|chrome_\d+_percent\.pak"),
        ("crashpad", rb"chrome_crashpad_handler|crashpad_client_linux\.cc"),
        ("wayland_connection", rb"failed to connect to wayland|failed to initialize wayland"),
        ("orbita_module", rb"\binvalid ORBIMG library\b"),
        ("image_header", rb"\b(?:invalid ELF header|ELF file too short|wrong ELF class)\b"),
        ("dart_snapshot", rb"\b(?:Dart_LoadELF|Dart_LoadELF_Memory|failed to load AOT snapshot)\b"),
        ("library_load", rb"error while loading shared libraries|cannot open shared object file"),
        ("profile_directory", rb"cannot create.*profile|failed to create.*user data directory"),
        ("memory_allocation", rb"out of memory|cannot allocate memory"),
        ("zygote_host", rb"\bzygote_host_impl_linux\.cc\b"),
        ("zygote_channel", rb"\bzygote_communication_linux\.cc\b|failed to communicate with zygote"),
        ("zygote_start", rb"\bzygote(?:_main)?_linux\.cc\b"),
        ("namespace_setup", rb"\bnamespace_sandbox\.cc\b"),
        ("credentials", rb"\bcredentials\.cc\b"),
        ("thread_state", rb"\bthread_helpers\.cc\b"),
        ("sandbox_setup", rb"\b(?:sandbox_linux|sandbox_seccomp_bpf_linux|sandbox_bpf)\.cc\b"),
        ("child_launch", rb"\b(?:child_process_launcher_helper_linux|launch_posix)\.cc\b"),
        ("graphics_start", rb"\b(?:gpu_init|gpu_process_host|gpu_data_manager_impl_private)\.cc\b"),
        ("thread_start", rb"\bpthread_create(?:\(\))? failed|failed to create (?:a )?thread"),
        ("shared_memory", rb"\b(?:platform_shared_memory_region_posix|shared_memory_posix|"
                          rb"shared_memory_tracker|discardable_shared_memory_manager)\.cc\b"),
        ("dbus", rb"\b(?:bus|object_proxy)\.cc\b.{0,100}\b(?:dbus|bus|org\.freedesktop)\b"),
        ("wayland_display", rb"\bwayland_(?:connection|display|window|surface|buffer_manager_"
                            rb"(?:host|gpu)|event_source|output|seat|pointer)\.cc\b"),
        ("graphics_compositor", rb"\b(?:viz_main_impl|display_compositor|skia_output_surface_impl|"
                                rb"context_provider_command_buffer|command_buffer_proxy_impl)\.cc\b"),
        ("renderer_host", rb"\brender_(?:process|frame|widget)_host_impl\.cc\b"),
        ("ipc_channel", rb"\b(?:channel_posix|ipc_channel_mojo|node_controller|connector|"
                        rb"broker_posix|node_channel)\.cc\b"),
        ("posix_files", rb"\b(?:file_posix|file_util_posix|safe_fd_posix|file_enumerator_posix)\.cc\b"),
        ("profile_lock", rb"\bprocess_singleton_posix\.cc\b"),
        ("v8_fatal", rb"\bfatal error in (?:v8\b|V8::)|\bfatal javascript invalid size error\b"),
        ("jit_permissions", rb"\b(?:setpermissions|recommitpages|set_permissions|mprotect)"
                            rb"(?:\b|\().{0,100}(?:failed|permission denied)|"
                            rb"\b(?:code_range|code-page-header-modification-scope|wasm-code-manager)\.cc\b"),
        ("v8_startup", rb"\b(?:v8_initializer|v8_init|v8_platform|gin_isolate_holder|isolate_holder|"
                       rb"startup-data-util|v8_context_snapshot|v8_isolate|v8_utils)\.cc\b"),
        ("allocator", rb"\b(?:page_allocator|page_allocator_internals_posix|partition_root|"
                      rb"partition_alloc|partition_alloc_support|partition_address_space|"
                      rb"address_pool_manager|shared_memory_mapping|allocator_shim)\.cc\b"),
        ("network_service", rb"\b(?:network_service_instance_impl|network_service|network_context|"
                            rb"host_resolver_manager|network_change_notifier_linux|dns_config_service_linux)\.cc\b"),
        ("service_launch", rb"\b(?:service_process_host_impl|utility_process_host|"
                           rb"browser_child_process_host_impl|browser_child_process_host)\.cc\b"),
        ("browser_startup", rb"\b(?:browser_main_loop|browser_main_runner_impl|"
                            rb"chrome_browser_main|chrome_browser_main_linux|startup_browser_creator|"
                            rb"browser_process_impl|chrome_main_delegate|content_main_runner_impl)\.cc\b"),
        ("renderer_startup", rb"\b(?:renderer_main|render_thread_impl|render_process_impl|"
                             rb"chrome_content_renderer_client|render_frame_impl)\.cc\b"),
        ("pthread_priority", rb"\b(?:platform_thread_linux|platform_thread_posix|"
                             rb"thread_type_delegate|thread_type_delegate_broker)\.cc\b"),
        ("file_backed_storage", rb"\b(?:sqlite_persistent_cookie_store|database|"
                                rb"important_file_writer|memory_mapped_file_posix|leveldb_env|"
                                rb"sqlite_persistent_store_backend_base)\.cc\b"),
        ("ipc_startup", rb"\b(?:core|invitation|ipcz_driver|node|portal|transport|message_pipe|"
                        rb"channel|multiprocess_test_helper|scoped_ipc_support)\.cc\b.{0,120}"
                        rb"\b(?:mojo|ipcz|ipc|pipe|channel|transport)\b"),
        ("resource_limit", rb"\b(?:too many open files|no space left on device|"
                           rb"resource temporarily unavailable|cannot allocate file descriptor)\b"),
    )
    # Chromium can report an absent render node before an independent
    # FATAL. Do not let either an earlier or a later warning hide a fatal
    # whose source is unknown. Never use application output as a pass gate.
    labels = []
    for raw in lines[:-1]:
        line = raw.removeprefix(b"stderr  ")
        severity = re.match(rb"(?:\[[^\[\]\r\n]{0,96}:|\[)?(FATAL|ERROR|WARNING|INFO):", line, re.I)
        level = severity[1].lower().decode("ascii") if severity else "unmarked"
        failed = bool(re.search(rb"\b[DP]?CHECK failed:", line, re.I))
        category = next((key for key, pattern in patterns if re.search(pattern, line, re.I)), None)
        if category is None:
            category = ("fatal_unclassified" if level == "fatal" else
                        "check_failed" if failed else "unclassified")
        labels.append(dict(category=category, severity=level, check_failed=failed))
    if details is not None:
        details["stderr_diagnostics"] = labels
    return max(reversed(labels), key=lambda entry: (
        entry["severity"] == "fatal", entry["check_failed"], entry["category"] != "unclassified",
    ))["category"]


def scanout(terminal, opened):
    """Look inside the default 960x600 content area, excluding Orbita chrome.

    A flat white/black buffer has no toolbar detail. A desktop, terminal or
    dialog has no large neutral page area. Ignore the centre pointer.
    """
    if (terminal[:2] != (1920, 1080) or opened[:2] != terminal[:2]
            or any(len(frame[2]) != 1920 * 1080 * 3 for frame in (terminal, opened))):
        raise ValueError("unexpected scanout size")
    delta = changed(terminal, opened, (560, 300, 1270, 720))
    pixels = opened[2]
    light = dark = samples = 0
    for y in range(420, 721, 6):
        for x in range(560, 1271, 6):
            i = 3 * (y * 1920 + x)
            rgb = pixels[i:i+3]
            light += min(rgb) >= 239
            dark += 15 <= min(rgb) and max(rgb) <= 60 and max(rgb) - min(rgb) <= 12
            samples += 1
    edges = set()
    for y in range(267, 364, 2):
        for x in range(505, 1315, 2):
            i = 3 * (y * 1920 + x)
            if abs(sum(pixels[i:i+3]) - sum(pixels[i+6:i+9])) >= 150:
                edges.add((x // 32, y // 8))
    neutral = max(light, dark) / samples
    return dict(visible=delta > .08 and neutral > .92 and len(edges) >= 10,
                changed_fraction=round(delta, 5), page_fraction=round(neutral, 5),
                toolbar_cells=len(edges))


def call_tokens(text, *, errors, primary=False):
    """Only bounded syscall numbers, errno labels and repeat counts."""
    role = "[MWCT]" if primary is None else "[MW]" if primary else "[CT]"
    call = (role + r"(\?|0|[1-9][0-9]{0,2})(?:/(\?|[1-9][0-9]{0,2}))?"
            r"(?:\((WritableCode|NoExec|SharedCeiling|ReadOnly|Filter)\))?"
            r"(?:x([1-9][0-9]{0,2}))?")
    tokens = text.split(" ")[1:]
    for token in tokens:
        m = re.fullmatch(call, token)
        if not m:
            return None
        nr, error, denied, count = m.groups()
        if (nr != "?" and int(nr) >= 512 or error not in (None, "?") and int(error) > 133
                or errors and not error or denied and (nr, error) != ("10", "13")
                or count and not 2 <= int(count) <= 255):
            return None
    return tokens


def primary_stream(raw):
    """Only kernel enums and a bounded slot of the pinned inventory."""
    fields = re.fullmatch(r"([^ ]{1,255}) sigtrap=(Default|Ignored|Handler)/(Blocked|Unblocked)", raw)
    if not fields:
        return None
    ops, action, mask = fields.groups()
    outcomes = {"Open": {"Done"}, "Map": {"Done"}, "Seek": {"Start", "Later"},
                "Write": {"Empty", "Short", "Full"},
                "Read": {"Empty", "Short", "Full", "Eof"},
                "Pread": {"Empty", "Short", "Full", "Eof"}}
    rows = []
    for item in ([] if ops == "none" else ops.split(",")):
        match = re.fullmatch(
            r"(Open|Map|Seek|Write|Read|Pread)/(Library|Image|Resource|Error|Output|Terminal|Pipe|Event|Other)"
            r"/(Done|Start|Later|Empty|Full|Short|Eof)"
            r"(?:@(Unlisted|[1-9]|[1-5][0-9]|6[0-4])/(Indexed|Unindexed))?", item)
        if not match or len(rows) >= 6:
            return None
        op, target, state, slot, directory = match.groups()
        if state not in outcomes[op] or slot and target != "Library":
            return None
        entry = dict(op=op, target=target, outcome=state)
        if slot:
            entry["package_library"] = dict(slot=None if slot == "Unlisted" else int(slot),
                                            parent_indexed=directory == "Indexed")
        rows.append(entry)
    return dict(main_io=rows, sigtrap=dict(disposition=action, blocked=mask == "Blocked"))


def resume_activity(body):
    """Process-family tail recorded by syscall-tail, not a thread attribution."""
    prefix = "linux: Wayland stopped: cannot resume calls"
    # Do not accept legacy address-based diagnostics, incomplete writes,
    # successful return values or arbitrary text from the application.
    stop = [m for m in STATS.finditer(body) if m[1] == "stop"]
    if len(stop) != 1:
        return None
    text = body[stop[0].end():]
    match = re.search("^" + re.escape(prefix) + r"([^\r\n]{0,3072})\r?\n", text, re.M)
    if not match:
        return None
    sample = {}
    family, separator, scope = match[1].partition(" primary_fault=")
    if separator:
        killed = "Orbita OS: user-mode fault - killing process, kernel continues"
        scope, has_stream, stream = scope.partition(" main_io=")
        primary = re.fullmatch(r"(Main|Worker) lookups=(.{1,384}) group=(.{1,512})", scope)
        if not primary or killed not in body[:stop[0].start()]:
            return None
        role, lookups, status = primary.groups()
        classes = child_activity(lookups)
        group = task_group(status, True)
        if (classes is None or "domain" in classes or group is None or not group["ready"]
                or role == "Main" and group["main"] != "Ready"
                or role == "Worker" and group["main"] == "Ready" and group["ready"] < 2):
            return None
        if has_stream:
            extra = primary_stream(stream)
            if role != "Main" or extra is None or len(extra["main_io"]) > group["main_calls"]:
                return None
            classes.update(extra)
        sample["primary_fault"] = dict(role=role, group=group, **classes)
    entries = family.split(" errors")
    if len(entries) != 2:
        return None
    for raw, field, limit in zip(entries, ("calls", "errors"), (32, 16)):
        if raw and not raw.startswith(" "):
            return None
        tokens = call_tokens(raw, errors=field == "errors", primary=None)
        if tokens is None or len(tokens) > limit:
            return None
        sample[field] = tokens
    return sample


def task_group(raw, primary):
    """Saved scheduler state, never a thread name, TID, fd or address."""
    categories = ("ready", "futex", "poll", "epoll", "read", "write", "child", "signal", "sleep", "other")
    keys = ("deadline", *categories, "timed")
    number = r"(0|[1-9][0-9]{0,9})"
    fields = (rf"(Primary|Outer|PrivateInit|Private|NestedInit|Nested) calls={number} main_calls={number}"
              r" recent((?: [^ \r\n]{2,40}){0,3}) errors((?: [^ \r\n]{2,40}){0,2})"
              r" main=(Ready|Futex|Poll|Epoll|Read|Write|Child|Signal|Sleep|Other|Gone)"
              + "".join(f" {key}={number}" for key in keys))
    match = re.fullmatch(fields, raw)
    if not match:
        return None
    domain, total, leader, calls, errors, main, *numbers = match.groups()
    counts = dict(zip(keys, map(int, numbers)))
    recent = call_tokens(calls, errors=False, primary=primary)
    failed = call_tokens(errors, errors=True, primary=primary)
    population = sum(counts[k] for k in categories)
    timed_max = sum(counts[k] for k in ("futex", "poll", "epoll", "signal", "sleep", "other"))
    if ((domain == "Primary") != primary or not int(leader) <= int(total) <= 0xffffffff
            or recent is None or failed is None or bool(int(total)) != bool(recent)
            or int(total) < max(len(recent), len(failed)) or not 0 < population <= 0xffffffff
            or main != "Gone" and not counts[main.lower()]
            or not counts["sleep"] <= counts["timed"] <= timed_max
            or counts["deadline"] > min(1, counts["timed"])
            or main in ("Ready", "Read", "Write", "Child", "Gone") and counts["deadline"]
            or main == "Sleep" and not counts["deadline"]):
        return None
    return dict(domain=domain, calls=int(total), main_calls=int(leader), recent=recent, errors=failed,
                main=main, **counts)


def task_activity(body, expected):
    """Keep the first post-frame snapshot and at most the last two updates."""
    if not expected:
        return None
    prefix = "linux: Wayland tasks "
    seen, rows, status = 0, [], None
    for line in body.splitlines():
        if sample := STATS.fullmatch(line):
            status = sample
        if not line.startswith(prefix):
            continue
        if not status or not int(status[8]) or len(line) > 12288:
            return None
        header, *parts = line[len(prefix):].split(" group=")
        info = re.fullmatch(r"(first|running) groups=([1-9][0-9]{0,2})( limit=24)?", header)
        if (not info or info[1] != status[1] or info[1] != ("running" if seen else "first")
                or int(info[2]) > 128 or (not info[3] and len(line) > 4096)
                or len(parts) != min(int(info[2]), 24 if info[3] else 8)
                or rows and int(status[2]) < rows[-1]["elapsed_ms"]):
            return None
        groups = [task_group(part, i == 0) for i, part in enumerate(parts)]
        if None in groups:
            return None
        if len(rows) == 3:
            del rows[1]
        rows.append(dict(phase=info[1], elapsed_ms=int(status[2]), groups=int(info[2]), samples=groups))
        seen, status = seen + 1, None
    return rows if seen == expected else None


def child_activity(raw):
    """Accept only kernel categories and compact syscall/errno summaries."""
    generic = r"(?:Proc|TaskList|Task|Files|Status|Namespace|UserMap|ProcOther|Drm|Cpu|System|Device|Other)"
    access = (r"(?:Program|ProgramDir|ProgramData|Install|Binary|Library|Shared|Release|Config|"
              r"ProgramPresent|ProgramAlternate|ProgramCodec|ProgramGraphics|ProgramLibrary|"
              r"SystemPresent|SystemAlternate|SystemCodec|SystemGraphics|SystemLibrary|"
              r"LibraryDirectory|LibraryData|Runtime|Temporary|Persistent|Home|Profile|UserData|UserCache)")
    entry = (rf"(?:(?:Open|Metadata)/{generic}|"
             rf"Access(?:Read|Write|Exec|Mixed)?/(?:{generic}|{access}))")
    control = r"(?:None|Rights|Credentials|Both|Truncated|Closed)"
    fields = (rf"(none|{entry}(?:,{entry}){{0,7}})"
              r"(?: package_library=(Unlisted|[1-9]|[1-5][0-9]|6[0-4])/(Indexed|Unindexed))?"
              r"(?: capset_denied=(SysAdminOnly|SysChrootOnly|OtherBits|OtherTask))?"
              r"(?: clone_eagain=(ThreadLimit|ProcessLimit|FamilyLimit|PrivatePidLimit))?"
              rf"(?: unix_control=({control}(?:,{control})?))?"
              r"(?: domain=(Outer|PrivateInit|Private|NestedInit|Nested) threads=(one|many)"
              r" calls((?: [^ \r\n]{2,40}){0,10}) errors((?: [^ \r\n]{2,40}){0,4}))?")
    match = re.fullmatch(fields, raw)
    if not match:
        return None
    lookups, slot, directory, capset, pressure, unix, domain, threads, calls, errors = match.groups()
    item = {}
    if lookups != "none":
        item["lookups"] = lookups.split(",")
    if slot:
        if not re.fullmatch(r"Access(?:Read|Write|Exec|Mixed)?/Program"
                            r"(?:Library|Graphics|Codec|Alternate|Present)", lookups.split(",")[-1]):
            return None
        item["package_library"] = dict(slot=None if slot == "Unlisted" else int(slot),
                                       parent_indexed=directory == "Indexed")
    if capset:
        item["capset_denied"] = capset
    if pressure:
        item["clone_eagain"] = pressure
    if unix:
        item["unix_control"] = unix.split(",")
    if domain:
        item.update(domain=domain, threads=threads)
        for key, text in (("calls", calls), ("errors", errors)):
            tokens = call_tokens(text, errors=key == "errors")
            if tokens is None:
                return None
            item[key] = tokens
    return item


def policy_activity(body, expected):
    """Return the latest complete monotone sample, without any guest values."""
    prefix = "linux: Wayland policy "
    if not expected:
        return None
    keys = ("rw_rx", "rx_rw", "map_wx", "map_rwx", "protect_wx", "protect_rwx",
            "first_wx", "memfd_exec", "anon_name", "landlock_version",
            "errata", "create", "other", "add", "restrict")
    domain = r"(?:Outer|PrivateInit|Private|NestedInit|Nested)"
    region = r"(?:Unmapped/Unknown|(?:Anonymous|Private|Shared|NoExec|Mixed)/(?:None|R|W|Rw|X|Rx|Mixed))"
    first = rf"(?:none|Map/(?:Wx|Rwx)/{domain}|Protect/(?:Wx|Rwx)/{domain}/{region})"
    previous, phase, seen = {}, None, 0
    for line in body.splitlines():
        if status := STATS.fullmatch(line):
            phase = status[1]
        if not line.startswith(prefix):
            continue
        items = line[len(prefix):].split(" ")
        fields = keys
        if len(items) == len(keys) + 2:
            fields = keys[:8] + ("memfd_overlap",) + keys[8:]
        if items[0] != phase or len(items) != len(fields) + 1:
            return None
        values = {}
        for name, item in zip(fields, items[1:]):
            key, _, value = item.partition("=")
            if key != name:
                return None
            if key == "first_wx":
                if not re.fullmatch(first, value) or previous.get(key, "none") not in ("none", value):
                    return None
                values[key] = value
            elif (not re.fullmatch("0|[1-9][0-9]{0,9}", value)
                  or not previous.get(key, 0) <= int(value) <= 0xffffffff):
                return None
            else:
                values[key] = int(value)
        if values.get("memfd_overlap", 0) > values["memfd_exec"] or previous and values.keys() != previous.keys():
            return None
        site = values["first_wx"]
        if site == "none":
            if any(values[k] for k in keys[2:6]):
                return None
        else:
            op, request, *_ = site.lower().split("/")
            if not values[op + "_" + request]:
                return None
        previous, phase = values, None
        seen += 1
    return previous if seen == expected else None


def pointer_activity(body):
    """Optional first gesture on one live surface. Queue drain alone proves no page response."""
    marker = "linux: Wayland pointer "
    stop = [m for m in STATS.finditer(body) if m[1] == "stop"]
    costs = list(wayland["COSTS"].finditer(body))
    if len(stop) != 1 or len(costs) != 1 or body.count(marker) != 1:
        return None
    state = r"(Queued|Sent|Drained)"
    count = r"(0|[1-9][0-9]{0,18})"
    event = re.search(rf"^{marker}stop press={state} at_press={count} "
                      rf"release=(Missing|Queued|Sent|Drained) at_release={count} "
                      rf"first_commit={count} accepted_commit={count}\r?$", body, re.M)
    if (not event or not stop[0].end() < costs[0].start() < event.start()
            or len(costs[0][4]) > 19 or len(stop[0][8]) > 19):
        return None
    press, release = event[1], event[3]
    at, up, first, accepted = map(int, (event[2], event[4], event[5], event[6]))
    total, frames = int(costs[0][4]), int(stop[0][8])
    ranks = {"Missing": 0, "Queued": 1, "Sent": 2, "Drained": 3}
    if (not 0 < frames <= total or not 0 < at <= total or ranks[release] > ranks[press]
            or (release == "Missing") != (up == 0) or up and not at <= up <= total
            or first and (release != "Drained" or not up < first <= total)
            or accepted and (frames < 2 or not 0 < first <= accepted <= total)):
        return None
    return dict(press=press, at_press=at, release=release, at_release=up,
                first_commit=first, accepted_commit=accepted)


# Exact vocabulary emitted by console/recent. Neither a file name, a
# numeric identifier nor an arbitrary diagnostic string is accepted here.
WRITE_SOURCES = frozenset("""
    Base Browser Component Dbus Files Graphics Ipc Media Memory Network Other
    Process Renderer Sandbox Service Thread Ui V8 Wayland
""".split())
WRITE_REASONS = frozenset("""
    Allocation Check Connect Denied Descriptor FileLimit Forbidden Gone Invalid
    Missing NotDirectory Other Pipe Refused Reset Retry Storage Timeout Unsupported
""".split())


def last_stderr_write(value, role, calls):
    """Describe the last accepted write, independently of the jobs summary."""
    parts = value.split("/")
    if len(parts) not in (3, 5):
        return None
    writer, op = parts[:2]
    if writer not in ("Latest", "Earlier", "Sibling", "Process") or op not in ("Write", "Writev"):
        return None
    if writer == "Latest":
        caller = {"Main": "M", "Worker": "W", "ChildMain": "C", "ChildWorker": "T"}[role]
        expected = caller + ("1" if op == "Write" else "20")
        # call_tokens already checked the repetition count. An errno,
        # different thread role or different syscall invalidates adjacency.
        if not calls or calls[-1].split("x", 1)[0] != expected:
            return None
    if len(parts) == 3:
        if parts[2] not in ("Blank", "Clipped", "Fragment", "Opaque"):
            return None
        return dict(writer=writer, call=op.lower(), record=parts[2])
    level, source, reason = parts[2:]
    if (level not in ("Fatal", "Error", "Warning", "Info")
            or source not in WRITE_SOURCES or reason not in WRITE_REASONS):
        return None
    return dict(writer=writer, call=op.lower(), record="Log",
                severity=level.lower(), source=source, reason=reason)


def breakpoint_activity(log, body):
    """Accept one final family total. Never attribute it to an individual thread."""
    prefix = "linux: Wayland breakpoint"
    origin = "linux: Wayland trap-origin"
    if prefix not in log:
        return {"invalid_breakpoint_activity": True} if origin in log else {}
    count = r"(0|[1-9][0-9]{0,18})"
    hit = re.search(r"^linux: Wayland breakpoints stop frames=" + count
                    + " restored=" + count + " terminated=" + count + " invalid=" + count
                    + r"\r?$", body, re.M)
    stops = [sample for sample in STATS.finditer(body) if sample[1] == "stop"]
    if not hit or log.count(prefix) != 1 or len(stops) != 1 or hit.start() < stops[0].end():
        return {"invalid_breakpoint_activity": True}
    frames, restored, terminated, invalid = map(int, hit.groups())
    if restored > frames:
        return {"invalid_breakpoint_activity": True}
    result = {"breakpoint_activity": dict(frames=frames, restored=restored,
                                          terminated=terminated, invalid=invalid)}
    # The caller role is from the first synchronous stop. Calls belong
    # to its whole thread group. A successful self post is family-wide.
    if origin not in log:
        return result
    site = re.search(r"^linux: Wayland trap-origin stop role=(Main|Worker|ChildMain|ChildWorker)"
                     r" sigtrap=(Default|Ignored|Handler)/(Blocked|Unblocked)"
                     r" calls((?: [^ \r\n=]{2,40}){0,10}) errors((?: [^ \r\n=]{2,40}){0,4})"
                     r"(?: stderr=(Before|Empty)(?: last_write=([A-Za-z0-9/]{1,72}))?)?"
                     r" self_posts=" + count + r"\r?$", body, re.M)
    if (not site or log.count(origin) != 1 or site.start() <= hit.end()
            or frames + terminated + invalid == 0):
        return {"invalid_breakpoint_activity": True}
    role, action, mask, calls, errors, stderr, last_write, posts = site.groups()
    primary = role in ("Main", "Worker")
    recent = call_tokens(calls, errors=False, primary=primary)
    failed = call_tokens(errors, errors=True, primary=primary)
    if recent is None or failed is None:
        return {"invalid_breakpoint_activity": True}
    result["trap_origin"] = dict(role=role, disposition=action, blocked=mask == "Blocked",
                                 group_calls=recent, group_errors=failed, family_self_posts=int(posts))
    if stderr:
        result["trap_origin"]["window_stderr"] = stderr
    if last_write:
        entry = last_stderr_write(last_write, role, recent)
        if stderr != "Before" or entry is None:
            return {"invalid_breakpoint_activity": True}
        result["trap_origin"]["last_write"] = entry
    return result


def page_fault_class(line):
    """Classify a complete user-mode page error without retaining register values."""
    word = r"0x[0-9a-f]{1,16}"
    match = re.fullmatch(r"Orbita OS FAULT: #PF page fault rip=" + word
                         + r" cr2=" + word + r" err=0x([0-9a-f]{1,2}) cs=0x2b rsp=" + word, line)
    if not match:
        return None
    # Only U/S, P, W/R and I/D. Reserved bits and impossible fetch-writes
    # need separate interpretation. Do not label them as ordinary misses.
    error = int(match[1], 16)
    if error & ~0x17 or not error & 4 or error & 0x12 == 0x12:
        return None
    return dict(access="execute" if error & 16 else ("write" if error & 2 else "read"),
                cause="protection" if error & 1 else "not_present")


def faults(log, mapped, job):
    """Attribute only counters and fixed CPU categories to this mapped window."""
    begin, end = mapped.end(), job.start() if job else len(log)
    body = log[begin:end]
    # Boot includes an intentional ring-3 fault. Do not count that self-test.
    killed = "Orbita OS: user-mode fault - killing process, kernel continues"
    result = {"user_faults": body.count(killed)}
    result.update(breakpoint_activity(log, body))
    if (job and job[2] == "139" and log.count("linux: Wayland stopped:") == 1
            and (activity := resume_activity(body))):
        result["resume_activity"] = activity
    if log.count("linux: Wayland pointer ") == 1 and (gesture := pointer_activity(body)):
        result["pointer_activity"] = gesture
    if tasks := task_activity(body, log.count("linux: Wayland tasks ")):
        result["task_activity"] = tasks
    if activity := policy_activity(body, log.count("linux: Wayland policy ")):
        result["policy"] = activity
    if result["user_faults"]:
        result["last_fault"] = "unclassified"
        lines = body[:body.rfind(killed)].splitlines()
        last = lines[-1] if lines else ""
        for prefix, kind in (("#GP general protection", "general_protection"),
                             ("#UD invalid opcode", "invalid_opcode"), ("#PF page fault", "page_fault")):
            if last.startswith("Orbita OS FAULT: " + prefix + " "):
                # Error 0x1a names IDT vector 3. It does not identify the
                # check that led there, nor justify reading a user's RIP.
                if kind == "general_protection" and " err=0x1a cs=0x2b " in last:
                    kind = "general_protection_idt3"
                result["last_fault"] = kind
                if kind == "page_fault" and (info := page_fault_class(last)):
                    result["page_fault_class"] = info
                break

    tag = "linux: Wayland child faults "
    previous = seen = 0
    phase = None
    if tag in log:
        for line in body.splitlines():
            if status := STATS.fullmatch(line):
                phase = status[1]
            if tag not in line:
                continue
            match = re.fullmatch(r"linux: Wayland child faults (first|running|stop) groups=([1-9][0-9]{0,18})",
                                 line)
            if not match or phase != match[1] or int(match[2]) < previous:
                result["invalid_child_faults"] = True
                break
            previous = int(match[2])
            seen += 1
            phase = None
        if seen != log.count(tag):
            result["invalid_child_faults"] = True
    # Keep only labels shared with the diagnostic kernel. Ignore unsolicited
    # data, extra records and malformed fields instead of copying file text.
    lookup = "linux: Wayland first child fault lookups="
    # A truncated counter or its orphaned detail must not turn a child
    # failure into a clean parent exit. Never copy its text to the report.
    if (log.count("linux: Wayland child fault") != seen
            or not previous and "linux: Wayland first child fault" in log):
        result["invalid_child_faults"] = True
    if previous and lookup in body and log.count(lookup) == 1:
        if match := re.search("^" + re.escape(lookup) + r"([^\r\n]{1,2048})\r?$", body, re.M):
            parts = match[1].split(" second_lookups=")
            if len(parts) <= min(previous, 2):
                items = [child_activity(text) for text in parts]
                if all(item is not None and (len(items) == 1 or "domain" in item) for item in items):
                    for key in ("lookups", "capset_denied"):
                        if key in items[0]:
                            result["child_" + key] = items[0][key]
                    if any(key in items[0] for key in ("domain", "clone_eagain", "unix_control")):
                        result["child_activity"] = items
    result["child_faults"] = previous
    # The desktop wrapper also returns 139 on unrelated errors. Attribute
    # this one only to an unambiguous stopped CPL3 primary, independently
    # of any prior errno or file label. Never keep an instruction address.
    if (result.get("resume_activity", {}).get("primary_fault")
            and result["user_faults"] == 1 and not previous
            and not result.get("invalid_child_faults")
            and result.get("last_fault") == "general_protection_idt3"
            and body.count("Orbita OS FAULT: ") == 1
            and re.fullmatch(r"Orbita OS FAULT: #GP general protection rip=0x[0-9a-fA-F]{1,16}"
                             r" err=0x1a cs=0x2b rsp=0x[0-9a-fA-F]{1,16}", last)):
        result["stop_source"] = "primary_cpu_idt3"
    return result


def window_pages(log):
    marker = "linux: Wayland pages "
    if marker not in log:
        return None
    pattern = "^" + marker + r"(mapped|first|stop)" + commands["PAGE_FIELDS"] + r"\r?$"
    rows = re.findall(pattern, log, re.M)
    phases = [row[0] for row in rows]
    if (len(rows) != log.count(marker) or phases not in
            (["mapped"], ["mapped", "first"], ["mapped", "stop"], ["mapped", "first", "stop"])):
        raise ValueError("invalid command paging milestones")
    result = {}
    last = {}
    for phase, *sample in rows:
        now = commands["page_counts"](sample)
        if any(now[k] < v for k, v in last.items()):
            raise ValueError("decreasing command paging totals")
        if phase == "mapped" and (now["images"] > 1 or now["reads"] or now["fetches"]
                                  or now["populated"] > now["deferred"]):
            raise ValueError("user faults before entering the command")
        result[phase] = last = now
    return result


def check(log, proof):
    """Keep terminal success, private mapping, accepted pixels and exit distinct."""
    row = dict(proof, passed=False, window_shown=False, stage="boot")

    def fail(reason):
        return dict(row, reason=reason)

    def counters(m):
        return dict(zip(wayland["FIELDS"], map(int, m.groups()[1:])))

    load = re.search(r"^desktop: load wayland pid=(\d+) mapping\+image=\d+ms sdk_pages=0\r?$", log, re.M)
    browser = proof.get("browser", "chromium")
    if browser not in BROWSERS:
        return fail("unknown_browser")
    if proof.get("yandex_no_first_run") and (browser != "yandex" or proof.get("renderer_test") is not True):
        return fail("invalid_renderer_mode")
    if browser == "yandex" and proof.get("diagnostic_jitless") and (
            proof["diagnostic_jitless"] is not True or proof.get("yandex_no_first_run") is not True
            or proof.get("renderer_test") is not True or proof.get("accelerator") != "kvm"):
        return fail("invalid_renderer_mode")
    marker = MAPPED.replace("chromium", BROWSERS[browser])
    mapped = re.search("^" + re.escape(marker) + r"(\d+)\r?$", log, re.M)
    presented = re.search(r"^linux: Wayland view presented (\d+)x(\d+) elapsed_ms=(\d+)\r?$", log, re.M)
    mount = re.search(r"^desktop: native window opened wayland pid=(\d+) mount_ms=\d+\r?$", log, re.M)
    job = JOB.search(log)
    stats = list(STATS.finditer(log))
    if job:
        row.update(exit=int(job[2]), slices=int(job[3]))
    if stats:
        row.update(counters(stats[-1]))
    if stopped := re.search(r"^linux: Wayland stopped: ([^\r\n]+)", log, re.M):
        row["runtime_category"] = next((name for prefix, name in RUNTIME_ERRORS.items()
                                        if stopped[1].startswith(prefix)), "unclassified")
    row["missing"] = [dict(nr=int(n), calls=int(c)) for n, c in re.findall(
        r"^linux: Wayland stop missing nr=(\d+) calls=(\d+)\r?$", log, re.M)]
    try:
        pages = window_pages(log)
    except ValueError:
        return fail("invalid_command_paging")
    if pages is not None:
        row["window_pages"] = pages
        if not mapped or not load:
            return fail("unmatched_command_paging")
    if any(token in log for token in FATAL) or log.count("UEFI entry reached") != 1:
        return fail("boot_or_execution_path")
    version = commands["ROW"].search(log)
    verified = version and "version" in proof and log.count("native: ORBIMG command ") == 1
    first_window = proof.get("window_first", False)
    if not first_window and not verified:
        return fail("version_not_verified")
    if verified and proof["version"].get("case", "chromium") != browser:
        return fail("wrong_version_probe")
    if not first_window:
        row["stage"] = "version"
    if not proof.get("launch_verified"):
        return fail("launch_not_verified")
    if (not load or (not first_window and load.start() <= version.start()) or int(load[1]) == 0
            or log.count("desktop: load wayland ") != 1):
        return fail("job_not_admitted")
    if first_window:
        expected = proof.get("window_bytes")
        if type(expected) is not int or not 0 < expected <= 512 << 20:
            return fail("window_image_not_verified")
        if version and (not job or version.start() <= job.end() or int(version[2]) != expected):
            return fail("window_not_first")
        before = log[:load.start()]
        if (any(f"packages: {kind} bytes={expected} " in before
                for kind in ("read on demand", "acquisition", "pipeline"))
                or "native: ORBIMG command " in before):
            return fail("window_not_first")
    else:
        expected = int(version[2])
    row.update(pid=int(load[1]), stage="admitted")
    if (log.count(EXIT) != int(bool(job)) or (job and job[4] != load[1])
            or log.count(OPEN) != int(bool(mount)) or (mount and mount[1] != load[1])):
        return fail("job_identity")
    if not mapped or load.start() >= mapped.start() or log.count("linux: Wayland mapped ") != 1:
        return fail("private_image_not_mapped")
    try:
        read = file_read(log, load.end(), mapped.start(), expected=expected, required=first_window)
    except ValueError:
        return fail("invalid_window_read")
    if read:
        row["file_read"] = read
    row.update(faults(log, mapped, job), mapped_ms=int(mapped[1]), stage="mapped")
    if any(mapped.end() < m.start() and counters(m)["clients"] for m in stats):
        row["stage"] = "connected"
    rejected = [m for m in stats if counters(m)["errors"]]
    protocol_error = bool(rejected)
    if rejected:
        reason = rejected[-1][0].partition(" last=")[2].rstrip("\r")
        row["protocol_category"] = DISPLAY_ERRORS.get(reason, "unclassified")
    if not presented:
        if protocol_error:
            return fail("wayland_protocol_error")
        if stopped:
            return fail("runtime_stopped_before_frame")
        if job:
            return fail("exit_before_buffer" if row.get("clients") else "exit_before_wayland")
        return fail("timeout_before_buffer" if row.get("clients") else "timeout_before_wayland")
    width, height, first = map(int, presented.groups())
    row.update(width=width, height=height, first_ms=first)
    initial = [m for m in stats if m[1] == "first"]
    decorations = "linux: Wayland desktop decorations negotiated"
    if (not mount or log.count("linux: Wayland view presented ") != 1
            or len(initial) != 1 or log.count(decorations) != 1
            or not mapped.start() < log.index(decorations) < presented.start() < initial[0].start() < mount.start()):
        return fail("unconfirmed_surface")
    start = counters(initial[0])
    if (not 320 <= width <= 4096 or not 240 <= height <= 4096
            or not 0 < first <= start["elapsed_ms"] or row["mapped_ms"] > first
            or not start["calls"] or not start["clients"] or start["frames"] != 1):
        return fail("unconfirmed_surface")
    row["stage"] = "presented"
    if not proof.get("scanout", {}).get("visible"):
        return fail("wayland_protocol_error" if protocol_error else "empty_or_unconfirmed_scanout")
    row.update(window_shown=True, stage="visible")
    if protocol_error:
        return fail("wayland_protocol_error")
    if not proof.get("close_sent"):
        return fail("window_disappeared")
    if not job:
        return fail("close_timeout")
    if row["exit"] or stopped:
        return fail("window_failed")
    final = list(wayland["ROW"].finditer(log))
    costs = list(wayland["COSTS"].finditer(log))
    if (len(final) != 1 or len(costs) != 1 or not row["slices"]
            or log.count("linux: Wayland stop elapsed_ms=") != 1
            or log.count("linux: Wayland frame costs stop ") != 1
            or not mount.start() < final[0].start() < costs[0].start() < job.start()
            or stats[-1].start() != final[0].start()
            or any(start[k] > row[k] for k in start)
            or not row["timers"]):
        return fail("incomplete_window_counters")
    cost = {k: int(v) for k, v in zip(wayland["COST_FIELDS"], costs[0].groups()) if v is not None}
    row["render"] = cost
    peer = "linux: Wayland peer snapshots "
    if peer in log:
        matches = list(re.finditer("^" + peer + r"(first|running|stop) commits=([1-9]\d{0,18})\r?$",
                                   log, re.M))
        values = [int(m[2]) for m in matches]
        if (len(matches) != log.count(peer) or not matches or values != sorted(values)
                or values[-1] > cost["commits"] or matches[-1][1] != "stop"
                or sum(m[1] == "stop" for m in matches) != 1
                or sum(m[1] == "first" for m in matches) > 1
                or not costs[0].end() < matches[-1].start() < job.start()
                or any(not initial[0].end() < m.start() < mount.start()
                       for m in matches if m[1] == "first")
                or any(not mount.end() < m.start() < final[0].start()
                       for m in matches if m[1] == "running")):
            return fail("invalid_peer_snapshots")
        row["peer_commits"] = values[-1]
    if (not cost["turns"] or cost["commits"] < row["frames"] or cost["bytes"] < 4 * width * height
            or cost["reused"] > row["frames"] or cost["replaced"] > cost["commits"]
            or not 0 < cost.get("copied_bytes", 0) <= cost["bytes"]
            or cost["partial_commits"] >= cost["commits"]
            or bool(cost["partial_commits"]) != (cost["copied_bytes"] < cost["bytes"])):
        return fail("unconfirmed_frame_copy")
    if proof.get("closed_fraction", 0) <= .08:
        return fail("screen_unchanged_on_close")
    row["stage"] = "closed"
    if row.get("invalid_child_faults"):
        return fail("invalid_child_faults")
    if row["child_faults"]:
        return fail("child_fault")
    if row["user_faults"]:
        return fail("user_fault")
    events = row.get("breakpoint_activity")
    if row.get("invalid_breakpoint_activity") or proof.get("breakpoint_diagnostics") and events is None:
        return fail("invalid_breakpoint_activity")
    if events and (events["terminated"] or events["invalid"] or events["restored"] != events["frames"]):
        return fail("breakpoint_not_restored")
    if not verified:
        return fail("version_not_verified")
    if proof.get("recording_truncated"):
        return fail("recording_budget_exceeded")
    if proof.get("renderer_test") or proof.get("url", "about:blank") != "about:blank":
        if (proof.get("renderer_test") is not True or first_window is not True or row["frames"] < 2
                or browser == "yandex" and proof.get("accelerator") != "kvm"
                or proof.get("record_window") and proof.get("recorded") is not True
                or proof.get("url") != document.URL or not document.prove(proof.get("document"))):
            return fail("document_not_verified")
        if browser == "yandex" and proof.get("diagnostic_jitless"):
            return dict(row, passed=True, reason="jitless_document_verified")
        return dict(row, passed=True, reason="document_verified")
    return dict(row, passed=True, reason="window_verified")


def persisted_result(serial, root, previous, name, timeout):
    """One time budget for persistence and the exact redirected file.

    A periodic sync while the shell is accepting keys is insufficient.
    Wait for the named, complete file even when the sync was unrelated.
    """
    deadline = time.monotonic() + timeout
    gui["wait_for_disk_sync"](serial, previous, timeout=timeout)
    while True:
        data = redirect(root / "disk.img", name)
        if data is not None:
            return data
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("missing guest result")
        time.sleep(min(.25, remaining))


def active_window(log):
    return (log.count(OPEN) == 1 and EXIT not in log and "linux: Wayland stop " not in log
            and "linux: Wayland stopped:" not in log and not any(tag in log for tag in FATAL))


def observe_document(qmp, serial, proof, terminal, capture):
    """Observe short-lived KVM frames without mistaking them for a stable page."""
    fast = proof.get("accelerator") == "kvm"

    def live():
        return active_window(serial.read_text(errors="replace"))

    def samples(name):
        start = time.monotonic()
        # The normal capture waits for two desktop statistics reports.
        # Poll the first 1.2 seconds directly, then resume the usual pacing.
        for attempt in range(62 if fast else 50):
            elapsed = time.monotonic() - start
            if elapsed >= 120:
                return
            quick = fast and attempt < 12 and elapsed < 1.2
            if quick and attempt:
                time.sleep(.04)
            if not live():
                return
            yield capture(name, settle=not quick), quick

    opened = terminal
    for opened, quick in samples("window"):
        initial = document.coverage(opened, document.INITIAL)
        page = proof["document"] = dict(initial=initial)
        if quick and initial < .95:
            continue
        scan = proof["scanout"] = scanout(terminal, opened)
        scan["visible"] = initial >= .95 and scan["toolbar_cells"] >= 10 and scan["changed_fraction"] > .08
        if not scan["visible"]:
            continue
        if not live():
            break
        start = time.monotonic()
        touch(qmp, 960, 590, quick=fast)
        page["clicked"] = True
        for updated, quick in samples("clicked"):
            transition = document.coverage(updated, document.CLICKED)
            page["transition"] = transition
            if transition < .95 or not live():
                continue
            page["response_ms"] = round((time.monotonic() - start) * 1000)
            # Never race a pending crash with Alt+F4. A fast colour change
            # still needs a settled frame after two normal GUI reports.
            opened = capture("settled") if quick else updated
            if live():
                page["after"] = document.coverage(opened, document.CLICKED)
            break
        break
    return opened


def exercise(qmp, out, root, verifier, *, proof, sizes):
    serial = root / "serial.log"
    browser = proof["browser"]
    program = BROWSERS[browser]
    launch = LAUNCH.replace("chromium", program)
    renderer = proof.get("renderer_test", False)
    if (renderer or proof.get("diagnostic_jitless")) and not proof.get("window_first"):
        raise ValueError("diagnostic modes require a window-first test")
    if proof.get("diagnostic_jitless"):
        if browser != "chromium" and not (browser == "yandex" and renderer
                                          and proof.get("yandex_no_first_run") is True
                                          and proof.get("accelerator") == "kvm"):
            raise ValueError("jitless requires Chromium or a KVM Yandex renderer without first run")
        launch = launch.replace("--enable-logging", "--js-flags=--jitless --enable-logging")
    if proof.get("yandex_no_first_run"):
        if browser != "yandex" or not renderer:
            raise ValueError("first-run switch requires the Yandex renderer test")
        launch = launch.replace("--enable-logging", "--no-first-run --enable-logging")
    if renderer:
        if browser == "yandex" and proof.get("accelerator") != "kvm":
            raise ValueError("Yandex renderer tests require KVM")
        launch = launch.removesuffix("about:blank") + document.URL
    key, _, capture, _ = actions(qmp, out, root, verifier, browser)

    def send(*codes, hold):
        codes = {("=",): ("equal",), ("_",): ("shift", "minus"),
                 ("%",): ("shift", "5")}.get(codes, codes)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def type_line(line):
        gui["type_console_text"](line, send)
        key("ret")

    def result(line, name, timeout=100):
        previous = gui["disk_sync_count"](serial)
        type_line(line)
        return persisted_result(serial, root, previous, name, timeout)

    def wait(marker, timeout):
        deadline = time.monotonic() + timeout
        next_health = time.monotonic() + 5
        while True:
            log = serial.read_text(errors="replace")
            if (marker in log or JOB.search(log) or any(t in log for t in FATAL)
                    or time.monotonic() >= deadline):
                return log
            if time.monotonic() >= next_health:
                # Report a lost test host promptly even when no frame
                # was presented and the video recorder has already stopped.
                qmp.call("query-status")
                next_health = time.monotonic() + 5
            time.sleep(.25)

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    first_window = proof.get("window_first", False)

    def version_control(selected):
        # Keep the existing foreground result contract as a control. When
        # mtools is absent, only the guest has checked the v5 directory size.
        version = result(f"{program} --version > version", "version", timeout=240)
        log = serial.read_text(errors="replace")
        if not selected:
            command = commands["ROW"].search(log)
            if not command or not 0 < int(command[2]) <= 512 << 20:
                raise ValueError("missing command size")
            selected = {program: int(command[2])}
        control, = commands["check"](log, [(browser, version)], selected)
        number = re.search(rb"\d+(?:\.\d+){3}", version)
        if number is None:
            raise ValueError("missing browser version")
        proof["version"] = dict(control, number=number[0].decode("ascii"))
        print("Verified", browser, proof["version"]["number"], flush=True)

    if first_window:
        if not sizes or program not in sizes:
            raise ValueError("window-first requires an inspected package disk")
        proof["window_bytes"] = sizes[program]
    else:
        version_control(sizes)

    # Verify all arguments before the native shell runs the command. An
    # overloaded TCG guest can lose individual key presses during typing.
    if result(f"echo {launch} > launch", "launch") != launch.encode():
        return
    proof["launch_verified"] = True
    if proof.get("record_window") and not first_window:
        # Only the scrubbed, one-line version was accepted by the control check.
        # Diagnostic output is never displayed in a recording.
        type_line("cat version")
        gui["wait_for_gui_cycles"](serial, 2)
    terminal = capture("terminal")
    print("Running", launch, flush=True)
    type_line("sh launch")
    log = wait(OPEN, 800 if proof.get("accelerator") == "tcg" else 300)
    if OPEN in log and not JOB.search(log):
        if renderer:
            opened = observe_document(qmp, serial, proof, terminal, capture)
            log = serial.read_text(errors="replace")
            if not active_window(log) and not JOB.search(log):
                log = wait(EXIT, 90)
        else:
            for _ in range(3):
                opened = capture("window")
                log = serial.read_text(errors="replace")
                if JOB.search(log):
                    break
                proof["scanout"] = scanout(terminal, opened)
                if proof["scanout"]["visible"]:
                    break
        if not JOB.search(log) and (not renderer or active_window(log)):
            key("alt", "f4")
            proof["close_sent"] = True
            log = wait(EXIT, 90)
            if JOB.search(log):
                closed = capture("closed")
                proof["closed_fraction"] = round(changed(opened, closed, (560, 300, 1270, 720)), 5)
    job = JOB.search(log)
    if job and int(job[2]) != 0:
        # Never cat the job output. Its contents are supplied by Chromium.
        gui["wait_for_gui_cycles"](serial, 1)
        hint = diagnostic(log, result("jobs > reason", "reason"), proof)
        if hint:
            proof["stderr_category"] = hint
    if first_window and job:
        # No foreground probe or lookup of the executable before the
        # window. An incomplete job can never pass the post-run control.
        version_control(sizes)


def main(opts):
    out = opts.out.resolve()
    if out.exists():
        raise FileExistsError("use a new output directory")
    proof = dict(browser=getattr(opts, "browser", "chromium"), url="about:blank", memory_mib=4096, accelerator=opts.cpu_accelerator)
    if getattr(opts, "breakpoint_diagnostics", False):
        proof["breakpoint_diagnostics"] = True
    if getattr(opts, "window_first", False):
        proof["window_first"] = True
    if getattr(opts, "renderer_test", False):
        proof.update(renderer_test=True, window_first=True, url=document.URL)
    if getattr(opts, "yandex_no_first_run", False):
        proof["yandex_no_first_run"] = True
    if getattr(opts, "jitless", False):
        proof.update(diagnostic_jitless=True, window_first=True)
    try:
        sizes = None
        if shutil.which("mdir") and shutil.which("mcopy"):
            sizes = commands["inspect"](opts.pkg, [proof["browser"]])
        proof["disk_size_checked"] = bool(sizes)
        def scenario(qmp, out, root, verifier):
            if not getattr(opts, "record_window", False):
                return exercise(qmp, out, root, verifier, proof=proof, sizes=sizes)
            from web_recording import recording
            # The encoder has a fixed size. UEFI may still be displaying a smaller mode.
            gui["wait_ready"](root / "serial.log", "software", 300)
            proof["record_window"] = True
            extra = {"limit_s": 1200} if proof.get("window_first") else {}
            with recording(qmp, out, gui["read_ppm"], **extra) as channel:
                exercise(channel, out, root, verifier, proof=proof, sizes=sizes)
            proof["recorded"] = True
            if getattr(channel, "truncated", False):
                proof["recording_truncated"] = True

        run(opts, scenario, cpus=1, network=False, desktop_mode=(1920, 1080, 4096))
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        # Exceptions can contain guest output or host paths. Do not copy
        # them into a shareable diagnostic or a terminal traceback.
        proof["fixture_error"] = type(error).__name__
    serial = out / "serial.log"
    report = check(serial.read_text(errors="replace") if serial.exists() else "", proof)
    if "fixture_error" in proof and (report["passed"] or not serial.exists()):
        report.update(passed=False, reason="fixture_failure")
    out.mkdir(parents=True, exist_ok=True)
    (out / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report), flush=True)
    print("ORBITA_" + proof["browser"].upper() + "_WINDOW_" + ("PASS" if report["passed"] else "FAIL"), flush=True)
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--browser", choices=BROWSERS, default="chromium")
    parser.add_argument("--breakpoint-diagnostics", action="store_true",
                        help="require the BSP breakpoint counters in the final window report")
    parser.add_argument("--window-first", action="store_true",
                        help="open the unprimed browser before running its version control (requires mtools)")
    parser.add_argument("--renderer-test", action="store_true",
                        help="verify a fixed offline page and JavaScript click (Yandex requires KVM)")
    parser.add_argument("--yandex-no-first-run", action="store_true",
                        help="request --no-first-run in the separate Yandex renderer test")
    parser.add_argument("--jitless", action="store_true",
                        help="request V8 jitless mode for Chromium or the KVM Yandex renderer without first run")
    parser.add_argument("--record-window", action="store_true",
                        help="capture the offline guest display from the terminal through window close")
    opts = parser.parse_args()
    if opts.yandex_no_first_run and not (opts.renderer_test and opts.browser == "yandex"):
        parser.error("first-run switch requires the Yandex renderer test")
    if opts.jitless and opts.browser != "chromium" and not opts.yandex_no_first_run:
        parser.error("jitless requires Chromium or a KVM Yandex renderer without first run")
    if opts.renderer_test and opts.browser == "yandex" and opts.cpu_accelerator != "kvm":
        parser.error("Yandex renderer tests require KVM")
    raise SystemExit(main(opts))
