"""PID 1 in an offline Linux reference boot. Never forward application output."""
import base64
import ctypes
import io
import json
import os
from pathlib import Path
import socket
import stat
import struct
import subprocess
import termios
import time
import tty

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
OMIT = {
    "core": (),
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


class Opens:
    """Kernel events on individual read-only files. No directory stream or ptrace."""
    def __init__(self, root, layout="full"):
        libc = ctypes.CDLL(None)
        self.fd = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
        self.keys = {}
        targets = WATCH | CORE_WATCH if layout == "core" else WATCH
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


def observe(channel, env, jitless, watcher, home):
    args = [str(PROGRAM)] + (["--js-flags=--jitless"] if jitless else [])
    opened, present = {}, {}
    window_at = frame_at = exited = png = None
    started = time.monotonic_ns()

    def elapsed():
        return (time.monotonic_ns() - started) // 1_000_000

    process = spawn(args, env, ROOT)
    while True:
        ms = elapsed()
        watcher.read(opened, ms)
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
            watcher = Opens(ROOT, layout)
            step = "profile"
            home = os.open("/home", os.O_DIRECTORY)
            expected = [".config"] if layout == "core" else []
            if os.listdir(home) != expected:
                raise ValueError("unexpected reference profile")
            step = "observation"
            result, picture = observe(channel, env, jitless, watcher, home)
            if layout != "full":
                result["layout"] = layout
    except Exception:
        result, picture = {"failure": step}, b""
    data = b"LINUX1 " + base64.b64encode(json.dumps(result).encode())
    data += b" " + base64.b64encode(picture) + b"\n"
    while data:
        data = data[os.write(port, data):]
    termios.tcdrain(port)
    os.close(port)
    ctypes.CDLL(None).reboot(0x4321FEDC)  # LINUX_REBOOT_CMD_POWER_OFF


if __name__ == "__main__":
    boot()
