#!/usr/bin/env python3
"""Build an optional, test-only user ABI input. Does not run upstream programs.

The stock image never contains downloaded third-party executables. Offline
fixtures use the same byte lengths and SHA-256 digests as the Orbita client.
"""
from __future__ import annotations

import argparse
import hashlib
import io
import re
import subprocess
from pathlib import Path
import tarfile
import tempfile
import urllib.request
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parents[1]
LOCK = ROOT / "tests/linux-packages/ports.lock"
SERVO_FIXTURE = ROOT / "scripts/fixtures/servo"
SERVO_PAGES = {
    "servo-page": "file:///home/servo.html",
    "servo-http": "http://10.0.2.2:18165/servo.html",
}
SERVO_SESSIONS = ("servo-live", "servo-navigation", "servo-https", "servo-webm")
TELEGRAM_PROBES = ("telegram-link", "telegram-quit", "telegram-window")
TELEGRAM_RELEASE = re.compile(
    r"/telegramdesktop/tdesktop/releases/download/v([0-9]+(?:\.[0-9]+){2})/"
    r"td-setup-linux-x64-\1\.tar\.xz"
)
CHROME_DEB = re.compile(
    r"/linux/chrome/deb/pool/main/g/google-chrome-stable/"
    r"google-chrome-stable_[0-9]+(?:\.[0-9]+){3}-[0-9]+_amd64\.deb"
)
CHROMIUM_PROBES = {f"{profile}-{kind}": profile
                   for profile in ("chromium", "chrome")
                   for kind in ("dom", "frame", "http")}


def catalog(profiles):
    requested = set(profiles)
    if "servo-media" in requested:
        requested.add("servo")
    for row in LOCK.read_text(encoding="utf-8").splitlines():
        if not row or row.startswith("#"):
            continue
        key, groups, length, digest, url = row.split()
        if set(groups.split(",")) & requested:
            parts = urlparse(url)
            if key == "telegram":
                if (parts.scheme != "https" or parts.netloc != "github.com"
                        or not TELEGRAM_RELEASE.fullmatch(parts.path)
                        or parts.params or parts.query or parts.fragment):
                    raise ValueError("unexpected Telegram Desktop release URL")
            elif parts.netloc == "dl.google.com":
                if (parts.scheme != "https" or key != "chrome"
                        or not CHROME_DEB.fullmatch(parts.path)
                        or parts.params or parts.query or parts.fragment):
                    raise ValueError("unexpected Chrome package URL")
            elif parts.scheme != "https" or parts.netloc not in {"dl-cdn.alpinelinux.org", "registry.npmjs.org", "distfiles.alpinelinux.org", "deb.debian.org", "github.com", "nodejs.org", "codeload.github.com", "static.crates.io"}:
                raise ValueError("unexpected download endpoint")
            yield key, int(length), digest, url


def download(folder: Path, length: int, digest: str, url: str) -> Path:
    name = urlparse(url).path.rsplit("/", 1)[1]
    if not name or name in (".", "..") or "\\" in name:
        raise ValueError("invalid package name")
    path = folder / name
    def check(candidate: Path):
        with candidate.open("rb") as stream:
            if candidate.stat().st_size == length and hashlib.file_digest(stream, "sha256").hexdigest() == digest:
                return
        raise ValueError(f"incorrect size or hash for {name}")

    if not path.exists():
        print("Downloading", name, flush=True)
        with tempfile.TemporaryDirectory(dir=folder) as work:
            part = Path(work) / "package"
            with urllib.request.urlopen(url, timeout=90) as source, part.open("xb") as output:
                remaining = length + 1
                while remaining:
                    data = source.read(min(remaining, 128 << 10))
                    if not data:
                        break
                    output.write(data)
                    remaining -= len(data)
            check(part)
            part.replace(path)
    else:
        check(path)
    return path


COMPONENTS = {
    "zed-snippet": ("zed", "snippet"),
    "servo-xpath": ("servo", "xpath"),
    "bun-schedule": ("bun", "test_schedule"),
}


def script(suite: str):
    if suite in CHROMIUM_PROBES:
        return [CHROMIUM_PROBES[suite]], [["@" + suite]]
    if suite == "sdk-native":
        profiles = ["gcc", "rustc"]
        return profiles, [["@profile", *profiles], ["@sdk-native"]]
    if suite in COMPONENTS:
        project, component = COMPONENTS[suite]
        profiles = ["rustc", project + "-source"]
        return profiles, [["@profile", *profiles], ["@component", project, component]]
    if suite in ("node-base", "node-build"):
        profiles = ["gcc", "python3", "node-source"]
        return profiles, [["@profile", *profiles], ["@" + suite]]
    if suite == "node-configure":
        return ["gcc", "python3", "node-source"], [
            ["@profile", "gcc", "python3", "node-source"],
            ["@offline", "/usr/bin/python3", "-B", "/node-v22.24.0/configure.py", "--ninja",
             "--without-npm", "--without-corepack", "--without-node-snapshot",
             "--without-node-code-cache", "--with-intl=none"],
            ["@offline", "/usr/bin/ninja", "-C", "/node-v22.24.0/out/Release", "-t", "query", "node"],
        ]
    if suite == "gcc":
        return [suite], [
            ["@profile", suite],
            ["/usr/bin/gcc", "--version"],
            ["/usr/bin/g++", "--version"],
            ["/usr/bin/gcc", "-o", "/tmp/c-proof", "/home/proof.c"],
            ["/tmp/c-proof"],
            ["/usr/bin/g++", "-std=c++17", "-o", "/tmp/cxx-proof", "/home/proof.cc"],
            ["/tmp/cxx-proof"],
            ["@offline", "/bin/touch", "/tmp/torque.actions_depends.stamp"],
            ["@offline", "/bin/touch", "/tmp/torque.actions_depends.stamp"],
            ["@offline", "/bin/test", "-f", "/tmp/torque.actions_depends.stamp"],
            ["/usr/bin/make", "-f", "/home/Makefile"],
            ["/usr/bin/ninja", "--version"],
        ]
    if suite == "python3":
        return [suite], [
            ["@profile", suite],
            ["/usr/bin/python3", "-B", "/home/proof.py"],
        ]
    if suite == "rustc":
        # The Alpine host compiler disables link-self-contained. Use its own
        # start/end objects and the distribution's dynamic musl interpreter.
        crt = "/usr/lib/rustlib/x86_64-alpine-linux-musl/lib/self-contained"
        return [suite], [
            ["@profile", suite],
            ["/usr/bin/rustc", "--version"],
            ["/usr/bin/rustc", "/home/proof.rs", "--edition=2021", "-C", "linker=/usr/bin/ld",
             "-C", "linker-flavor=ld", "-L", "native=/usr/lib", "-C", "target-feature=-crt-static",
             "-C", f"link-args={crt}/Scrt1.o {crt}/crti.o {crt}/crtbeginS.o {crt}/crtendS.o "
             f"{crt}/crtn.o --dynamic-linker=/lib/ld-musl-x86_64.so.1 -lc -lgcc_s",
             "-C", "codegen-units=1", "-o", "/tmp/rust-proof"],
            ["/tmp/rust-proof"],
            ["/usr/bin/cargo", "--version"],
        ]
    if suite == "cargo":
        return ["rustc"], [
            ["@profile", "rustc"],
            ["@offline", "/home/build.sh", "first"],
            ["@offline", "/bin/sh", "-ec", "/home/build.sh second"],
            ["@offline", "/usr/bin/cargo", "build", "--offline", "--manifest-path", "/home/Cargo.toml"],
            ["@offline", "/home/target/debug/orbita-proof"],
        ]
    if suite == "zed-spec":
        return ["zed"], [
            ["@profile", "zed"],
            ["@offline", "/zed.app/libexec/zed-editor", "--system-specs"],
        ]
    if suite == "zed":
        return [suite], [
            ["@profile", suite],
            ["/zed.app/bin/zed", "--version"],
            ["/zed.app/libexec/zed-editor", "--help"],
        ]
    if suite == "servo-webm":
        return ["servo-media"], [["@profile", "servo-media"], ["@servo-media"]]
    if suite == "servo-media":
        return [suite], [["@profile", suite], ["/servo/servoshell", "--version"]]
    if suite in SERVO_SESSIONS:
        return ["servo"], [["@profile", "servo"], ["@" + suite]]
    if suite in SERVO_PAGES:
        return ["servo"], [["@profile", "servo"], ["@servo-page", SERVO_PAGES[suite]]]
    if suite == "gdbus":
        return ["gdbus"], [["@profile", "gdbus"], ["@offline", "/usr/bin/gdbus", "help"]]
    if suite in TELEGRAM_PROBES:
        # Separate the GNU loader's dependency listing from entering the
        # original application. These probes never attach a network device.
        if suite == "telegram-window":
            return ["telegram"], [["@profile", "telegram"], ["@telegram-frame"]]
        program = "/Telegram/Telegram"
        command = (["/lib64/ld-linux-x86-64.so.2", "--list", program]
                   if suite == "telegram-link" else [program, "-quit"])
        return ["telegram"], [["@profile", "telegram"], ["@offline", *command]]
    if suite == "steam-installer":
        # Run the actual launcher with no IP sockets and no dialog helper.
        # It must refuse to download Steam after preparing its private home.
        check = (
            'status=0; /usr/games/steam || status=$?; echo "launcher exit=$status"; '
            'test "$status" = 1; dir="$HOME/.steam/debian-installation"; test -d "$dir"; '
            'for link in root steam; do test -L "$HOME/.steam/$link"; '
            'test "$(readlink "$HOME/.steam/$link")" = "$dir"; done; '
            'test ! -e "$dir/deb-installer"; echo "links ready in $dir"'
        )
        return [suite], [["@profile", suite], ["@offline", "/bin/sh", "-ec", check]]
    if suite == "dash":
        check = (
            'sum=0; for n in 1 2 3 4 5 6; do sum=$((sum+n)); done; '
            'mkdir -p /home/a/b; ln -s a/b /home/link; '
            'test "$(readlink /home/link)" = a/b; echo "dash sum $((sum*2))"'
        )
        return [suite], [["@profile", suite], ["@offline", "/bin/sh", "-ec", check]]
    if suite == "chrome":
        return [suite], [["@profile", suite], ["@offline", "/opt/google/chrome/chrome", "--version"]]
    if suite in ("chromium", "servo"):
        program = "/servo/servoshell" if suite == "servo" else "/usr/lib/chromium/chromium"
        return [suite], [["@profile", suite], [program, "--version"]]
    if suite == "bun-online":
        return [], [
            ["@elf", "install", "bun"],
            ["@elf", "bun", "-e", 'console.log("Orbita Bun",Bun.version,6*7)'],
        ]
    if suite == "online":
        return [], [
            ["@elf", "install", "qjs"],
            ["@elf", "qjs", "-e", 'console.log("Orbita network port",6*7)'],
        ]
    if suite == "bootstrap":
        return [], [["@elf", "build", "tcc"], ["@elf", "tcc-built", "-version"]]
    if suite == "node-online":
        return [], [
            ["@elf", "install", "node"],
            ["@elf", "node", "-e", 'console.log("Orbita V8", process.versions.v8, 6*7)'],
        ]
    if suite == "process-local":
        return ["tcc"], [["@offline", "/usr/bin/tcc", "-run", "/tmp/process-local.c"]]
    if suite == "process-pidfd":
        return ["dash"], [["@profile", "dash"], ["@offline", "/home/pidfd"]]
    if suite == "memory-pie":
        return ["dash"], [["@profile", "dash"], ["@offline", "/home/protect"]]
    if suite == "memory":
        return ["tcc"], [["@offline", "/usr/bin/tcc", "-run", "/tmp/protect.c"]]
    if suite == "process":
        return ["tcc"], [
            ["/usr/bin/tcc", "-run", "/process.c"],
            ["/bin/sh", "-c", "/bin/echo 'shell child 42' && exit 0"],
        ]
    if suite == "compiler":
        return ["tcc", "tcc-source"], [["@build-tcc"]]
    if suite == "compiler-offline":
        return ["tcc", "tcc-source"], [
            ["@build-tcc"], ["@test-tcc"], ["@offline", "/tmp/tcc-built", "-run", "/tmp/no-net.c"],
        ]
    if suite == "tcp-parallel":
        return ["node"], [[
            "/usr/bin/node", "-e",
            'const net = require("node:net");let count=0;'
            'for(const tag of [65,66]){'
            'const s=net.createConnection({host:"10.0.2.2",port:18166});let got=0;'
            's.on("connect",()=>s.write(Buffer.alloc(8192,tag)));'
            's.on("data",buf=>{if(!buf.equals(Buffer.alloc(buf.length,tag+1)))process.exit(2);'
            'got+=buf.length;if(got>8192)process.exit(3);});'
            's.on("end",()=>{if(got!==8192)process.exit(4);'
            'if(++count===2)console.log("parallel TCP verified",count*got);});'
            's.setTimeout(15000,()=>process.exit(5));}',
        ]]
    if suite == "tcp":
        return ["node"], [
            ["/usr/bin/node", "-e",
             'const net=require("node:net");let data="";'
             'const s=net.createConnection({host:"10.0.2.2",port:18164});'
             's.on("connect",()=>s.write("orbita guest\\n"));'
             's.on("data",buf=>{data+=buf.toString();'
             'if(data.endsWith("\\n")){if(data!=="reply 42\\n")process.exit(2);'
             'console.log("tcp round trip",data.trim());s.destroy();}});'
             's.setTimeout(5000,()=>process.exit(3));'],
        ]
    if suite == "node":
        return ["node"], [
            ["/usr/bin/node", "--version"],
            ["/usr/bin/node", "-e",
             'const fs=require("node:fs");console.log("V8",process.versions.v8);'
             'fs.writeFileSync("/tmp/check","abc");'
             'console.log("sync",fs.readFileSync("/tmp/check","utf8"));'
             'Promise.resolve(42).then(n=>console.log("promise",n));'
             'setTimeout(()=>console.log("timer ok"),3);'
             'fs.readFile("/tmp/check",(e,b)=>console.log("async",e?e.message:b.toString()));'],
        ]
    if suite == "bun":
        return ["bun"], [
            ["/package/bin/bun", "--version"],
            ["/package/bin/bun", "-e", 'console.log("Bun",Bun.version,6*7)'],
        ]
    if suite != "base":
        raise ValueError("not a test suite")
    return ["qjs", "tcc"], [
        ["/bin/sh", "-ec", "mkdir -p /tmp/build && cd /tmp/build && touch ready && test -f ready && echo 'Orbita build shell ready'"],
        ["/usr/bin/qjs", "-e",
         'console.log("JS sum",Array.from({length:100},(_,i)=>i+1).reduce((x,y)=>x+y,0))'],
        ["/usr/bin/tcc", "-version"],
        ["/usr/bin/tcc", "-run", "/main.c"],
        ["/usr/bin/tcc", "-run", "/signals.c"],
        ["/usr/bin/tcc", "-run", "/ipc.c"],
        ["/usr/bin/tcc", "-nostdlib", "-shared", "-Wl,-e,_start", "-o", "/tmp/a", "/direct.c"],
        ["/tmp/a"],
    ]


def private_image(suite="memory-pie"):
    """Compile only our fixture. Execution belongs to the Orbita guest."""
    # The selector is never a user-supplied path, even for direct callers.
    stem = {"memory-pie": "protect", "process-pidfd": "pidfd"}[suite]
    source = ROOT / "scripts/fixtures/elf" / f"{stem}.c"
    with tempfile.TemporaryDirectory() as folder:
        image = Path(folder) / stem
        subprocess.run(["x86_64-linux-gnu-gcc", "-std=gnu11", "-Wall", "-Wextra", "-Werror",
                        "-fPIE", "-pie", "-pthread", "-O2", str(source), "-o", str(image)], check=True)
        data = image.read_bytes()
    if data[:7] != b"\x7fELF\x02\x01\x01" or data[16:20] != b"\x03\0\x3e\0":
        raise ValueError("expected a position-independent x86-64 executable")
    return data


def archive(suite: str, output: Path, cache: Path, trace: bool):
    profiles, commands = script(suite)
    output.parent.mkdir(parents=True, exist_ok=True)
    cache.mkdir(parents=True, exist_ok=True)
    # Runtime profile tests deliver exact package bytes. Recompressing XZ
    # and gzip payloads wastes CPU without reducing the test image.
    raw = (suite in SERVO_PAGES or suite in SERVO_SESSIONS or suite in CHROMIUM_PROBES
           or suite in ("memory-pie", "process-pidfd", "chromium", "chrome", "dash", "steam-installer", "gdbus", *TELEGRAM_PROBES, "servo", "servo-media", "zed", "zed-spec", "gcc", "python3", "rustc", "cargo", "node-configure", "node-base", "node-build", "sdk-native", *COMPONENTS))
    with tarfile.open(output, "w:gz", format=tarfile.PAX_FORMAT, compresslevel=0 if raw else 5) as tar:
        def add(name, data):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))

        add("test.args", "".join("\t".join(args) + "\n" for args in commands).encode())
        if trace or suite == "memory-pie":
            add("debug.trace", b"")
        if suite == "memory-pie":
            add("home/protect", private_image())
        elif suite == "process-pidfd":
            add("home/pidfd", private_image(suite))
        if suite in ("servo-page", "servo-live"):
            for name in ("servo.html", "servo.css", "servo.js"):
                add("home/" + name, (SERVO_FIXTURE / name).read_bytes())
        if suite == "servo-webm":
            for name in ("media.html", "orbit.webm"):
                add("home/" + name, (SERVO_FIXTURE / name).read_bytes())
        if suite == "process-local":
            add("tmp/process-local.c", (ROOT / "scripts/fixtures/elf/process-local.c").read_bytes())
        if suite == "memory":
            add("tmp/protect.c", (ROOT / "scripts/fixtures/elf/protect.c").read_bytes())
        if suite == "compiler-offline":
            add("tmp/no-net.c", br'''#include <errno.h>
#include <stdio.h>
#include <sys/socket.h>
int main(void) {
    if (socket(AF_INET, SOCK_STREAM, 0) >= 0 || errno != EAFNOSUPPORT) return 1;
    if (socket(AF_INET6, SOCK_DGRAM, 0) >= 0 || errno != EAFNOSUPPORT) return 2;
    int pair[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, pair)) return 3;
    puts("IP disabled and local socket pair ready");
    return 0;
}
''')
        if suite == "gcc":
            add("home/proof.c", br'''#include <stdio.h>
int main(void) {
    volatile int x = 6;
    printf("C from source %d\n", x * 7);
    return x * 7 != 42;
}
''')
            add("home/proof.cc", br'''#include <array>
#include <cstdio>
int main() {
    std::array<int, 2> values{6, 7};
    const auto [a, b] = values;
    std::printf("C++17 from source %d\n", a * b);
    return a * b != 42;
}
''')
            add("home/Makefile", b"check:\n\t@/tmp/cxx-proof\n\t@echo 'Make recipe complete'\n")
        if suite == "cargo":
            add("home/build.sh", b"""#!/usr/bin/env sh\nset -eu\nprintf 'script interpreter %s\\n' "$1"\n""")
            add("home/Cargo.toml", b'''[package]
name = "orbita-proof"
version = "1.0.0"
edition = "2021"
[dependencies]
helper = { path = "helper" }
''')
            add("home/helper/Cargo.toml", b'''[package]
name = "helper"
version = "1.0.0"
edition = "2021"
''')
            add("home/helper/src/lib.rs", b'pub fn multiply(a: i32, b: i32) -> i32 { a * b }\n')
            add("home/build.rs", b'fn main() { println!("cargo:rustc-env=ORB_FACTOR=7"); }\n')
            add("home/src/main.rs", b'''fn main() {
    let n = helper::multiply(6, env!("ORB_FACTOR").parse().unwrap());
    assert_eq!(n, 42);
    println!("Cargo build script and path dependency {n}");
}
''')
        if suite == "rustc":
            add("home/proof.rs", br'''fn main() {
    let n: u32 = [6, 7].iter().product();
    assert_eq!(n, 42);
    println!("Rust from source {n}");
}
''')
        if suite == "python3":
            add("home/proof.py", b'import json, math\nprint("Python script", math.prod(json.loads("[6, 7]")))\n')
        if suite == "process":
            add("process.c", br'''#include <sys/wait.h>
#include <unistd.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
extern char **environ;
static volatile int private = 42;
int main(void) {
    int p[2], status;
    if (pipe(p)) return 1;
    pid_t parent = getpid(), child = fork();
    if (child < 0) { perror("fork"); return 2; }
    if (!child) {
        if (getppid() != parent || getpid() == parent) _exit(3);
        private = 17;
        close(p[0]);
        if (dup2(p[1], STDOUT_FILENO) < 0) _exit(4);
        close(p[1]);
        char *args[] = {"echo", "child 42", NULL};
        execve("/bin/absent", args, environ);
        if (errno != ENOENT) _exit(5);
        execve("/bin/echo", args, environ);
        _exit(6);
    }
    close(p[1]);
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status) ||
        WEXITSTATUS(status) || private != 42) return 7;
    char out[32] = {0};
    if (read(p[0], out, sizeof(out)-1) != 9 || strcmp(out,"child 42\n")) return 8;
    if (read(p[0], out, 1)) return 9;
    close(p[0]);
    if (waitpid(child, &status, WNOHANG) != -1 || errno != ECHILD) return 10;
    puts("fork exec wait pipe result 42");
    char line[32768];
    memset(line, ' ', sizeof(line));
    strcpy(line + sizeof(line) - sizeof("echo long argv verified"), "echo long argv verified");
    char *recipe[] = {"sh", "-ec", line, NULL};
    execve("/bin/sh", recipe, environ);
    return 11;
}
''')
        if suite == "base":
            add("main.c", b'#include <stdio.h>\nint main(void){printf("TCC guest result %d\\n",6*7);return 0;}\n')
            add("signals.c", br'''#include <signal.h>
#include <stdio.h>
static volatile sig_atomic_t value;
static void handler(int n) { if (n == SIGUSR1) value = 42; }
int main(void) {
    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set, SIGUSR1);
    if (signal(SIGUSR1, handler) == SIG_ERR) return 1;
    if (sigprocmask(SIG_BLOCK, &set, NULL) || raise(SIGUSR1) || value) return 2;
    if (sigprocmask(SIG_UNBLOCK, &set, NULL) || value != 42) return 3;
    printf("signal result %d\n", (int)value);
    return 0;
}
''')
            add("ipc.c", br'''#define _GNU_SOURCE
#include <sys/socket.h>
#include <sys/wait.h>
#include <sys/stat.h>
#include <fcntl.h>
#include <sys/uio.h>
#include <unistd.h>
#include <string.h>
#include <stdio.h>
int main(void) {
    int pair[2];
    if (socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, pair)) return 1;
    char data[4] = {0};
    struct iovec send[2] = {{"4", 1}, {"2", 1}};
    struct iovec recv[1] = {{data, sizeof data}};
    struct msghdr m = {0};
    m.msg_iov = send;
    m.msg_iovlen = 2;
    if (sendmsg(pair[0], &m, MSG_NOSIGNAL) != 2) return 2;
    m.msg_iov = recv;
    m.msg_iovlen = 1;
    if (recvmsg(pair[1], &m, 0) != 2 || strcmp(data, "42")) return 3;
    if (shutdown(pair[0], SHUT_WR) || read(pair[1], data, 1)) return 4;
    if (write(pair[1], "ok", 2) != 2 || read(pair[0], data, 2) != 2 || strcmp(data,"ok")) return 5;
    close(pair[0]);
    close(pair[1]);
    puts("local IPC result 42");

    int chan[2], enabled = 1;
    if (socketpair(AF_UNIX, SOCK_SEQPACKET, 0, chan)) return 6;
    if (setsockopt(chan[0], SOL_SOCKET, SO_PASSCRED, &enabled, sizeof enabled)) return 7;
    union {
        struct cmsghdr align;
        char bytes[CMSG_SPACE(sizeof(int)) + CMSG_SPACE(sizeof(struct ucred))];
    } ctrl = {0};
    m.msg_control = ctrl.bytes;
    m.msg_controllen = sizeof ctrl.bytes;
    pid_t child = fork();
    if (child < 0) return 8;
    if (child == 0) {
        close(chan[0]);
        int endpoint[2];
        if (socketpair(AF_UNIX, SOCK_STREAM, 0, endpoint)) _exit(9);
        m.msg_controllen = CMSG_SPACE(sizeof(int));
        struct cmsghdr *c = CMSG_FIRSTHDR(&m);
        c->cmsg_len = CMSG_LEN(sizeof(int));
        c->cmsg_level = SOL_SOCKET;
        c->cmsg_type = SCM_RIGHTS;
        memcpy(CMSG_DATA(c), &endpoint[0], sizeof(int));
        if (sendmsg(chan[1], &m, MSG_EOR) != 4) _exit(10);
        close(endpoint[0]);
        if (read(endpoint[1], data, 2) != 2 || memcmp(data, "42", 2)) _exit(11);
        _exit(0);
    }
    close(chan[1]);
    if (recvmsg(chan[0], &m, MSG_CMSG_CLOEXEC) != 4 || (m.msg_flags & MSG_CTRUNC)) return 12;
    struct ucred cred = {0};
    int received = -1;
    for (struct cmsghdr *c = CMSG_FIRSTHDR(&m); c; c = CMSG_NXTHDR(&m, c)) {
        if (c->cmsg_level != SOL_SOCKET) return 13;
        if (c->cmsg_type == SCM_CREDENTIALS && c->cmsg_len == CMSG_LEN(sizeof cred))
            memcpy(&cred, CMSG_DATA(c), sizeof cred);
        if (c->cmsg_type == SCM_RIGHTS && c->cmsg_len == CMSG_LEN(sizeof(int)))
            memcpy(&received, CMSG_DATA(c), sizeof(int));
    }
    if (cred.pid != child || cred.uid != getuid() || cred.gid != getgid()) return 14;
    if (received < 0 || fcntl(received, F_GETFD) != FD_CLOEXEC) return 15;
    struct stat st;
    if (fstat(received, &st) || !S_ISSOCK(st.st_mode)) return 16;
    if (write(received, "42", 2) != 2) return 17;
    int status;
    if (waitpid(child, &status, 0) != child || status) return 18;
    close(received);
    close(chan[0]);
    puts("fd transfer verified");
    return 0;
}
''')
            add("direct.c", b'void _start(void){__asm__ volatile("mov $60, %eax; xor %edi, %edi; syscall");}')
        for key, length, digest, url in catalog(profiles):
            path = download(cache, length, digest, url)
            if raw:
                entry = tarfile.TarInfo("archives/" + key)
                entry.size = length
                with path.open("rb") as package:
                    tar.addfile(entry, package)
                continue
            with tarfile.open(path, "r:gz", ignore_zeros=True) as src:
                for member in src:
                    # Never unpack to the host filesystem or invoke scripts.
                    if member.name.startswith(".") or "/" not in member.name:
                        continue
                    if member.name.startswith("/") or ".." in member.name.split("/"):
                        raise ValueError("unexpected archive member")
                    if member.isfile() or member.issym() or member.islnk():
                        tar.addfile(member, src.extractfile(member) if member.isfile() else None)
    return output.stat().st_size


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", choices=("base", "process", "process-local", "process-pidfd", "memory", "memory-pie", "node", "bun", "online", "tcp", "tcp-parallel", "compiler", "compiler-offline", "bootstrap", "node-online", "bun-online", "chromium", "chrome", "dash", "steam-installer", "gdbus", *TELEGRAM_PROBES, "servo", "servo-media", "zed", "zed-spec", "gcc", "python3", "rustc", "cargo", "node-configure", "node-base", "node-build", "sdk-native", *COMPONENTS, *SERVO_PAGES, *SERVO_SESSIONS, *CHROMIUM_PROBES))
    parser.add_argument("output", type=Path)
    parser.add_argument("--cache", type=Path, default=ROOT / "target/elf-downloads")
    parser.add_argument("--trace", action="store_true")
    args = parser.parse_args()
    print(args.output, archive(args.suite, args.output, args.cache, args.trace), "bytes")


if __name__ == "__main__":
    main()
