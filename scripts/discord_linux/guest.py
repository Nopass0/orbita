"""PID 1 in an offline Linux reference boot. Never forward application output."""
import base64
import ctypes
import errno
import io
import json
import os
from pathlib import Path
import re
import socket
import stat
import struct
import subprocess
import termios
import time
import tty

if __package__:
    from . import processes
else:
    import orbita_reference_processes as processes

ROOT = Path("/opt/Discord")
RUNTIME = Path("/run/user/1000")
PROGRAM = ROOT / "Discord"
WATCH = {
    "program": "Discord", "library": "libffmpeg.so", "sandbox_helper": "chrome-sandbox",
    "crash_reporter": "chrome_crashpad_handler", "app_archive": "resources/app.asar",
    "build_info": "resources/build_info.json", "updater_addon": "updater.node",
    "updater_launcher": "updater_launcher", "egl": "libEGL.so", "gles": "libGLESv2.so",
}
MODULES = Path("/home/.config/discord/1.0.177/modules")
CORE_WATCH = {
    "module_index": MODULES / "installed.json",
    "core_entry": MODULES / "discord_desktop_core/index.js",
    "core_archive": MODULES / "discord_desktop_core/core.asar",
}
NODE_WATCH = {
    "node_package": "resources/node_modules/discord_desktop_core/package.json",
    "node_entry": "resources/node_modules/discord_desktop_core/index.js",
    "node_archive": "resources/node_modules/discord_desktop_core/core.asar",
}
BUNDLED_WATCH = {
    "bundled_package": "resources/modules/discord_desktop_core/package.json",
    "bundled_entry": "resources/modules/discord_desktop_core/index.js",
    "bundled_archive": "resources/modules/discord_desktop_core/core.asar",
}
OMIT = {
    "core": (),
    "node": (),
    "bundled": (),
    "full": (),
    "files": ("crash_reporter", "updater_launcher", "egl", "gles"),
    "files_crashpad": ("updater_launcher", "egl", "gles"),
}
PROFILE = ("configuration", "profile", "singleton_lock", "settings", "logs", "modules")
WAIT = 45
LIMIT = 384 << 10
ENV = {
    "HOME": "/home", "USER": "orbita", "LANG": "C", "PATH": "/usr/bin:/bin",
    "TZ": "UTC", "TMPDIR": "/tmp", "XDG_RUNTIME_DIR": str(RUNTIME),
    "DBUS_SESSION_BUS_ADDRESS": "unix:path=" + str(RUNTIME / "bus"),
    "XDG_SESSION_TYPE": "wayland",
}
UNPRIVILEGED = dict(user=1000, group=1000, extra_groups=(), start_new_session=True,
                    stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, close_fds=True)


# A fixed list shared by the isolated guest and the host-side receipt
# checker. Each counter tests equality at syscall entry. Failed lookups
# are therefore visible even when they never produce IN_OPEN.
PROFILE_ROOT = MODULES.parent.parent
CORE_NAME = "discord_desktop_core"
CORE_ROOT = MODULES / CORE_NAME
TRACE_ROOT = Path("/run/core-check/events/syscalls")
LEGACY_CALLS = ("openat", "newfstatat", "statx")
LINK_FIELDS = {"readlink": "path", "readlinkat": "pathname"}
TRACE_CALLS = (*LEGACY_CALLS, "newstat", "newlstat", "access", "faccessat", "faccessat2",
               "open", "openat2", *LINK_FIELDS)
TRACE_STATES = ("unavailable", "unsupported", "probe_failed", "setup_failed", "invalid", "observed")


def candidates(root):
    return (root, root / "installed.json", root / CORE_NAME, root / CORE_NAME / "package.json",
            root / CORE_NAME / "index.js", root / CORE_NAME / "core.asar")


def direct(root):
    # A lookup for the module directly under a directory differs from
    # looking up the directory itself. Account for Node file extensions
    # and package entry points without enumerating a user's directory.
    name = root / CORE_NAME
    return (name, name.with_suffix(".js"), name.with_suffix(".json"), name.with_suffix(".node"),
            name / "package.json", name / "index.js", name / "core.asar")


LOOKUPS = {
    "owner_info": (ROOT / "resources/build_info.json",),
    "configuration": (PROFILE_ROOT, PROFILE_ROOT / "settings.json"),
    "version": (MODULES.parent,),
    "version_entry": direct(MODULES.parent),
    "version_index": (MODULES.parent / "installed.json", MODULES.parent / "modules.json"),
    "profile_entry": direct(PROFILE_ROOT),
    "owner_entry": direct(ROOT),
    "resource_entry": direct(ROOT / "resources"),
    "node_version": candidates(MODULES.parent / "node_modules"),
    "node_profile": candidates(PROFILE_ROOT / "node_modules"),
    "node_owner": candidates(ROOT / "node_modules"),
    "node_unpacked": candidates(ROOT / "resources/app.asar.unpacked/node_modules"),
    "modules": (MODULES,),
    "module_index": (CORE_WATCH["module_index"],),
    "core_directory": (CORE_ROOT,),
    "core_package": (CORE_ROOT / "package.json",),
    "core_entry": (CORE_WATCH["core_entry"],),
    "core_archive": (CORE_WATCH["core_archive"],),
    "numbered": candidates(MODULES / (CORE_NAME + "-1")),
    "unversioned": candidates(PROFILE_ROOT / "modules"),
    "uppercase": candidates(PROFILE_ROOT.with_name("Discord") / "1.0.177/modules"),
    "bundled": candidates(ROOT / "modules"),
    "packaged": candidates(ROOT / "resources/node_modules"),
    "relative": (Path("installed.json"), Path(CORE_NAME), Path(CORE_NAME + "/index.js")),
    # Relative arguments deliberately stay relative. They can resolve
    # against AT_FDCWD or a directory descriptor that this check never
    # identifies. Account for the same known names at each possible base.
    "relative_files": tuple(map(Path, ("index.js", "core.asar", "package.json",
                                        CORE_NAME + "/package.json", CORE_NAME + "/core.asar"))),
    "relative_modules": candidates(Path("modules")),
    "relative_version": candidates(Path("1.0.177/modules")),
    "relative_profile": candidates(Path("discord/1.0.177/modules")),
    "relative_home": candidates(Path(".config/discord/1.0.177/modules")),
    "relative_node": candidates(Path("node_modules")),
    "relative_resources": candidates(Path("resources/node_modules")),
    # Preserve './' and the final slash in comparisons. Path normalizes
    # them, so only these explicitly written variants are plain strings.
    "relative_dot": tuple("./" + str(path) for path in candidates(Path("modules"))),
    "relative_entry": ("./" + CORE_NAME, "./" + CORE_NAME + "/index.js",
                       "./" + CORE_NAME + "/package.json", "./" + CORE_NAME + "/core.asar"),
    "trailing_directory": tuple(str(path) + "/" for path in
                                (PROFILE_ROOT, MODULES.parent, MODULES, CORE_ROOT,
                                 Path("modules"), Path("modules") / CORE_NAME, Path(CORE_NAME))),
    "node_asar": candidates(ROOT / "resources/app.asar/node_modules"),
    "node_parent": candidates(ROOT.parent / "node_modules"),
    "node_root": candidates(Path("/node_modules")),
    "node_home": candidates(Path("/home/.node_modules")),
    "resource_modules": candidates(ROOT / "resources/modules"),
    "unpacked_modules": candidates(ROOT / "resources/app.asar.unpacked/modules"),
}


def rule(call, label):
    # No pathname, directory contents, argv, or user pointer is recorded.
    # A single common_type bin receives hits only on the fixed names.
    targets = LOOKUPS["owner_info"] if label == "probe" else LOOKUPS[label]
    field = LINK_FIELDS.get(call, "filename")
    paths = " || ".join(f'{field}.ustring == "{target}"' for target in targets)
    who = "==" if label == "probe" else "!="
    return (f"hist:keys=common_type:size=128:name=orb_{call}_{label} "
            f"if common_pid {who} 1 && ({paths})\n")


def counters(text, call):
    # Parse aggregate counters only. Never forward trace text to the host.
    counts = {}
    for entry in text.split("# trigger info:")[1:]:
        header = entry.splitlines()[0]
        tag = re.findall(rf"\bname=orb_{call}_([a-z_]+)\b", header)
        hits = re.findall(r"(?m)^\s*Hits:\s*([0-9]+)\s*$", entry)
        drops = re.findall(r"(?m)^\s*Dropped:\s*([0-9]+)\s*$", entry)
        if (len(tag) != 1 or tag[0] not in (*LOOKUPS, "probe") or tag[0] in counts
                or drops != ["0"] or len(hits) != 1):
            raise ValueError("invalid fixed lookup counters")
        counts[tag[0]] = min(65535, int(hits[0]))
    return counts


def calibration(call):
    # No external address, bind, connection, payload, or client descriptor.
    # Only anonymous local sockets, each closed before the actual test.
    if call == "socket":
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM):
            return True
    if call == "pair":
        left, right = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        with left, right:
            return True
    if call == "cred":
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
            stream.setsockopt(socket.SOL_SOCKET, socket.SO_PASSCRED, 1)
            return True
    # PID 1 touches only a pinned public file before installing the IN_OPEN
    # watches. Raw calls avoid glibc changing which stat interface it uses.
    kernel = ctypes.CDLL(None, use_errno=True)
    name = ctypes.c_char_p(os.fsencode(LOOKUPS["owner_info"][0]))
    out = ctypes.create_string_buffer(512)
    if call in ("open", "openat", "openat2"):
        flags = os.O_PATH | os.O_CLOEXEC
        if call == "open":
            fd = kernel.syscall(2, name, flags, 0)
        elif call == "openat":
            fd = kernel.syscall(257, -100, name, flags, 0)
        else:
            how = (ctypes.c_uint64 * 3)(flags, 0, 0)
            fd = kernel.syscall(437, -100, name, how, ctypes.sizeof(how))
        if fd < 0:
            return False
        os.close(fd)
        return True
    if call == "newstat":
        return kernel.syscall(4, name, out) == 0
    if call == "newlstat":
        return kernel.syscall(6, name, out) == 0
    if call == "access":
        return kernel.syscall(21, name, os.F_OK) == 0
    if call == "faccessat":
        return kernel.syscall(269, -100, name, os.F_OK) == 0
    if call == "faccessat2":
        return kernel.syscall(439, -100, name, os.F_OK, 0) == 0
    if call in LINK_FIELDS:
        # The pinned build information is a regular file. Reject any
        # result other than the expected "not a symbolic link" error.
        ctypes.set_errno(0)
        if call == "readlink":
            result = kernel.syscall(89, name, out, 1)
        else:
            result = kernel.syscall(267, -100, name, out, 1)
        return result == -1 and ctypes.get_errno() == errno.EINVAL
    if call == "newfstatat":
        return kernel.syscall(262, -100, name, out, 0) == 0
    return call == "statx" and kernel.syscall(332, -100, name, 0, 0x7ff, out) == 0


def start_lookup(call):
    if os.getpid() != 1 or os.getuid() != 0:
        return "unavailable"
    event = TRACE_ROOT / ("sys_enter_" + call)
    if not (event / "hist").is_file():
        return "unavailable"
    phase = "unsupported"
    try:
        def add(label):
            with (event / "trigger").open("a") as target:
                target.write(rule(call, label))

        add("probe")
        phase = "probe_failed"
        if not calibration(call) or counters((event / "hist").read_text(), call) != {"probe": 1}:
            return phase
        phase = "setup_failed"
        for label in LOOKUPS:
            add(label)
        return "observed"
    except (ValueError, OSError):
        return phase


def lookups(active):
    result = {}
    for call, state in active.items():
        if state != "observed":
            result[call] = {"status": state}
            continue
        try:
            table = counters((TRACE_ROOT / ("sys_enter_" + call) / "hist").read_text(), call)
            if table.pop("probe", 0) != 1 or table.keys() != LOOKUPS.keys():
                raise ValueError("incomplete fixed lookup counters")
            result[call] = {"status": state, "attempts": {k: n for k, n in table.items() if n}}
        except (ValueError, OSError):
            result[call] = {"status": "invalid"}
    return result


def lookup_table(results):
    # Keep the complete dictionary in the host receipt. On the bounded
    # serial wire, name its columns once and send unsigned 16-bit counts.
    columns = list(LOOKUPS)
    rows = {}
    for call, report in results.items():
        if report["status"] != "observed":
            rows[call] = report["status"]
            continue
        counts = [report["attempts"].get(label, 0) for label in columns]
        words = struct.pack(f"<{len(columns)}H", *counts)
        rows[call] = {"counts": base64.b64encode(words).decode("ascii")}
    return dict(columns=columns, rows=rows)


def watched(layout):
    if layout == "bundled":
        return WATCH | CORE_WATCH | BUNDLED_WATCH
    if layout == "node":
        return WATCH | CORE_WATCH | NODE_WATCH
    return WATCH | CORE_WATCH if layout == "core" else WATCH


class Opens:
    """Kernel events on individual read-only files. No directory stream or ptrace."""
    def __init__(self, root, layout="full"):
        libc = ctypes.CDLL(None)
        self.fd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
        self.keys = {}
        targets = watched(layout)
        for label, path in targets.items():
            if label in OMIT[layout]:
                if (root / path).exists():
                    raise ValueError("unexpected file in reference boot")
                continue
            watch = libc.inotify_add_watch(self.fd, os.fsencode(root / path), 0x20)  # IN_OPEN
            if watch < 0 or watch in self.keys:
                raise ValueError("invalid watch")
            self.keys[watch] = label

    def read(self, seen, ms):
        while True:
            try:
                data = os.read(self.fd, 16384)
            except BlockingIOError:
                return
            for watch, flags, _, length in struct.iter_unpack("iIII", data):
                if length or flags != 0x20 or watch not in self.keys:
                    raise ValueError("invalid event")
                seen.setdefault(self.keys[watch], ms)

    def close(self):
        os.close(self.fd)


def profile(home, seen, ms):
    # Query only fixed directory entries. Neither follow a profile symlink
    # nor read its target. A presence sample does not prove a read attempt.
    def sample(fd, leaf, label, check):
        try:
            if check(os.stat(leaf, dir_fd=fd, follow_symlinks=False).st_mode):
                seen.setdefault(label, ms)
        except FileNotFoundError:
            pass

    def visit(parent, name, action):
        try:
            d = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
        except (FileNotFoundError, NotADirectoryError):
            return
        try:
            action(d)
        finally:
            os.close(d)

    def account(fd):
        seen.setdefault("profile", ms)
        sample(fd, "SingletonLock", "singleton_lock", stat.S_ISLNK)
        sample(fd, "settings.json", "settings", stat.S_ISREG)
        sample(fd, "logs", "logs", stat.S_ISDIR)
        sample(fd, "modules", "modules", stat.S_ISDIR)
        visit(fd, "1.0.177", lambda version: sample(version, "modules", "modules", stat.S_ISDIR))

    def config(fd):
        seen.setdefault("configuration", ms)
        for folder in ("discord", "Discord"):
            visit(fd, folder, account)

    visit(home, ".config", config)


def rectangles(node):
    # Ignore titles and identifiers supplied by a client. Sway's PID and
    # Linux's executable inode must independently agree.
    pid, rect = node.get("pid"), node.get("rect", {})
    if (node.get("visible") is True and node.get("shell") == "xdg_shell"
            and type(pid) is int and pid > 1):
        x, y, w, h = (rect.get(k) for k in ("x", "y", "width", "height"))
        if all(type(n) is int for n in (x, y, w, h)) and min(w, h) >= 32:
            try:
                if os.path.samefile(f"/proc/{pid}/exe", PROGRAM):
                    yield x, y, w, h
            except FileNotFoundError:
                pass
    for group in ("nodes", "floating_nodes"):
        for child in node.get(group, []):
            yield from rectangles(child)


def tree(channel):
    def take(count):
        data = bytearray()
        while len(data) < count:
            chunk = channel.recv(count - len(data))
            if not chunk:
                raise ValueError("disconnected compositor")
            data.extend(chunk)
        return data

    channel.sendall(struct.pack("<6sII", b"i3-ipc", 0, 4))
    magic, count, kind = struct.unpack("<6sII", take(14))
    if magic != b"i3-ipc" or kind != 4 or not 0 < count <= 256 << 10:
        raise ValueError("invalid compositor message")
    return json.loads(take(count))


def frame(rect, env):
    from PIL import Image
    x, y, width, height = rect
    if x < 0 or y < 0 or x + width > 1600 or y + height > 1200:
        return None
    response = subprocess.run(["grim", "-s", "0.5", "-g", f"{x},{y} {width}x{height}", "-"],
                              timeout=6, env=env, stdout=subprocess.PIPE, **UNPRIVILEGED)
    if response.returncode or not 0 < len(response.stdout) <= LIMIT:
        return None
    with Image.open(io.BytesIO(response.stdout), formats=("PNG",)) as image:
        if (image.width <= 800 and image.height <= 600
                and any(hi - lo >= 24 for lo, hi in image.convert("RGB").getextrema())):
            return response.stdout
    return None


def spawn(args, env, cwd="/"):
    return subprocess.Popen(args, env=env, cwd=cwd, stdout=subprocess.DEVNULL, **UNPRIVILEGED)


def session(channel):
    service = dict(ENV, HOME="/run/compositor")
    bus = spawn(["dbus-daemon", "--session", "--nofork", "--nopidfile",
                 "--address=" + ENV["DBUS_SESSION_BUS_ADDRESS"]], service)
    compositor = spawn(["sway", "-c", "/sway.conf"], dict(
        service, WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_HEADLESS_OUTPUTS="1",
        WLR_LIBINPUT_NO_DEVICES="1"))
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if compositor.poll() is not None or bus.poll() is not None:
            break
        ipc = [p for p in RUNTIME.glob("sway-ipc.*.sock") if p.is_socket()]
        wayland = [p for p in RUNTIME.glob("wayland-[0-9]") if p.is_socket()]
        if len(ipc) == len(wayland) == 1 and (RUNTIME / "bus").is_socket():
            channel.settimeout(4)
            channel.connect(str(ipc[0]))
            if tree(channel).get("type") == "root":
                return dict(ENV, WAYLAND_DISPLAY=wayland[0].name)
        time.sleep(0.05)
    raise RuntimeError("private session failed")


def encode_result(result):
    # Keep the same 4096-byte payload limit even at saturated counters.
    return base64.b64encode(json.dumps(result, separators=(",", ":")).encode())


def run_probe(program):
    try:
        return subprocess.run([program], env=ENV, stdout=subprocess.DEVNULL, timeout=3,
                              **UNPRIVILEGED).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


def observe(channel, env, jitless, watcher, home, launches=None):
    args = [str(PROGRAM)] + (["--js-flags=--jitless"] if jitless else [])
    opened, present = {}, {}
    window_at = frame_at = exited = png = None
    started = time.monotonic_ns()

    def elapsed():
        return (time.monotonic_ns() - started) // 1_000_000

    process = spawn(args, env, ROOT)
    if launches is not None:
        for group in processes.PRIMARY:
            launches.arm(group, process.pid)
        launches.sample("armed", elapsed)
    while True:
        ms = elapsed()
        watcher.read(opened, ms)
        if launches is not None:
            for path in processes.FILES:
                if path in opened:
                    launches.sample(path, elapsed)
        profile(home, present, ms)
        exited = process.poll()
        if exited is not None or ms >= WAIT * 1000 or (frame_at is not None and ms >= frame_at + 1000):
            break
        if png is None:
            for rect in rectangles(tree(channel)):
                if elapsed() > WAIT * 1000:
                    break
                if window_at is None:
                    window_at = elapsed()
                    if launches is not None:
                        launches.sample("window", elapsed)
                if elapsed() >= window_at + 250:
                    png = frame(rect, env)
                    now = elapsed()
                    if now > WAIT * 1000:
                        png = None
                        break
                    if png:
                        frame_at = now
                        break
        time.sleep(0.05)
    if launches is not None:
        launches.sample("last", elapsed)
    watcher.close()
    os.close(home)
    return (dict(jitless=jitless, open_ms=opened, present_ms=present, window_ms=window_at,
                 frame_ms=frame_at, observed_ms=elapsed(), exit_code=exited), png or b"")


def boot():
    if os.getpid() != 1 or os.getuid() != 0:
        raise RuntimeError("only inside the disposable guest")
    port = os.open("/dev/ttyS0", os.O_WRONLY | os.O_NOCTTY)
    tty.setraw(port)
    attrs = termios.tcgetattr(port)
    attrs[4] = attrs[5] = termios.B115200
    termios.tcsetattr(port, termios.TCSANOW, attrs)
    step = "isolation"
    try:
        if sorted(os.listdir("/sys/class/net")) != ["lo"]:
            raise RuntimeError("unexpected network interface")
        flags = Path("/proc/cmdline").read_text().split()
        jitless = "reference_jitless=1" in flags
        (layout,) = [name for name in OMIT if "reference_layout=" + name in flags]
        with socket.socket(socket.AF_UNIX) as channel:
            step = "compositor"
            env = session(channel)
            step = "watches"
            active = {call: start_lookup(call) for call in TRACE_CALLS} if layout in ("core", "node", "bundled") else {}
            launches = processes.Observer(run_probe, calibration) if layout in ("files", "files_crashpad") else None
            watcher = Opens(ROOT, layout)
            step = "profile"
            home = os.open("/home", os.O_DIRECTORY)
            expected = [".config"] if layout in ("core", "node", "bundled") else []
            if os.listdir(home) != expected:
                raise ValueError("unexpected reference profile")
            step = "observation"
            result, picture = observe(channel, env, jitless, watcher, home, launches)
            if launches is not None:
                result["processes"] = launches.result()
            if active:
                result["module_table"] = lookup_table(lookups(active))
            if layout != "full":
                result["layout"] = layout
    except Exception:
        result, picture = {"failure": step}, b""
    data = b"LINUX1 " + encode_result(result)
    data += b" " + base64.b64encode(picture) + b"\n"
    while data:
        data = data[os.write(port, data):]
    termios.tcdrain(port)
    os.close(port)
    ctypes.CDLL(None).reboot(0x4321FEDC)  # LINUX_REBOOT_CMD_POWER_OFF


if __name__ == "__main__":
    boot()
