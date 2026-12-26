#!/usr/bin/env python3
"""Exercise website camera consent and revocation inside Orbita's browser.

Uses a throwaway TLS identity on the reserved host.orbita.test domain. The
test endpoint cannot forward traffic and never receives camera pixels.
Run qemu-web-online.py separately for public DNS, TLS and site performance.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import runpy
import socket
import ssl
import subprocess
import tempfile
import threading
import time

import gui_fixture

HERE = Path(__file__).resolve().parent
web = runpy.run_path(str(HERE / "qemu-web-online.py"))
camera = runpy.run_path(str(HERE / "qemu-camera.py"))
tls = runpy.run_path(str(HERE / "vm-https.py"))
HOST = "host.orbita.test"
REQUEST = f"CONNECT {HOST}:443 HTTP/1.1\r\nHost: {HOST}:443\r\n\r\n".encode("ascii")
PAGE = b"""<!doctype html><html lang="en"><head><title>Studio</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
body {margin:0; padding:28px; color:#18283d; background:#edf2f8; font-family:sans-serif}
main {margin:auto; max-width:560px}
h1 {font-size:32px; line-height:40px; margin:14px 0 6px}
p {font-size:16px; color:#52647c; margin:0 0 21px}
header {font-size:14px; color:#2056a3; font-weight:bold}
video {display:block; width:100%; height:232px; border-radius:18px; background:#131929}
#status {padding:14px 0; font-weight:bold; color:#157264}
</style></head><body><main><header>ORBITA STUDIO</header><h1>Camera preview</h1>
<p>Private test on this device</p><video autoplay playsinline muted></video>
<p id="status">Waiting for permission</p></main>
<script>
const video=document.querySelector("video"), statusLine=document.querySelector("#status");
function report(state, text) {
    statusLine.textContent=text;
    fetch("/"+state);
}
(async()=>{
    const stream=await navigator.mediaDevices.getUserMedia({video:true,audio:false});
    const [track]=stream.getVideoTracks();
    track.onended=()=>report("ended","Camera off");
    video.srcObject=stream;
    await video.play();
    const still=await new ImageCapture(track).takePhoto(), b=await still.bytes();
    if(track.readyState!=="live" || video.paused || !video.videoWidth ||
       still.type!=="image/jpeg" || b.length<128 || b[0]!==255 || b[1]!==216 ||
       b[b.length-2]!==255 || b[b.length-1]!==217) throw Error("frame");
    report("live","Live preview and photo verified");
})().catch(e=>report("error","Camera unavailable: "+e.name));
</script></body></html>"""


class Studio(BaseHTTPRequestHandler):
    def setup(self):
        self.request.settimeout(30)
        # The probe kernel supports CONNECT. Accept exactly our endpoint;
        # never open a connection to a destination supplied by the guest.
        if self.request.recv(len(REQUEST), socket.MSG_WAITALL) != REQUEST:
            raise ValueError("unexpected test endpoint")
        self.request.sendall(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        self.request = self.server.context.wrap_socket(self.request, server_side=True)
        super().setup()

    def do_GET(self):
        if (self.request.version() != "TLSv1.3"
                or self.request.selected_alpn_protocol() != "http/1.1"
                or self.headers.get("Host") != HOST
                or self.path not in ("/", "/live", "/ended", "/error")):
            self.send_error(404)
            return
        self.server.seen.append(self.path)
        body = PAGE if self.path == "/" else b"ok"
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8" if self.path == "/" else "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)


def group_center(rows, minimum):
    best = []
    current = []
    for y in rows:
        if current and current[-1] + 1 != y:
            current = []
        current.append(y)
        if len(current) > len(best):
            best = current
    if len(best) >= minimum:
        return best[len(best)//2]
    return None


def allow_button(screen):
    w, h, pixels = screen
    # The default wallpaper is also blue. Require a broad, uniform strip
    # of the enabled button colour inside the centre of the browser window.
    x = w//2 + 32

    def blue(y):
        for col in (x-9, x, x+104):
            pos = (y*w + col)*3
            r, g, b = pixels[pos:pos+3]
            if not (20 <= r <= 53 and 80 <= g <= 119 and b >= 208):
                return False
        return True

    y = group_center((y for y in range(h//2, h-35) if blue(y)), 20)
    return (x, y) if y is not None else None


def stop_button(screen):
    """Find the red native stop control, including in a windowed browser."""
    w, h, pixels = screen
    x0, x1 = (w-101, w-8) if w < 800 else (w//2+185, w//2+470)
    columns = {}
    for y in range(25, h//3):
        red = []
        for x in range(x0, x1):
            i = (y*w + x)*3
            r, g, b = pixels[i:i+3]
            if r > 155 and r > b+60 and r > g+50 and b < 125:
                red.append(x)
        if len(red) >= 4 and red[-1]-red[0] < 90:
            columns[y] = red
    y = group_center(columns, 5)
    if y is not None:
        return ((columns[y][0] + columns[y][-1])//2, y)
    return None


def preview_changed(before, after, bar):
    """Check the centre of the video. Ignore chrome, clock and page title."""
    w, h, a = before
    if after[:2] != (w, h):
        return False
    b = after[2]
    midpoint = w//2
    changed = 0
    for y in range(bar+200, min(bar+380, h-24), 3):
        for x in range(midpoint-112, midpoint+112, 3):
            i = (y*w + x)*3
            if sum(abs(a[i+j] - b[i+j]) for j in range(3)) > 42:
                changed += 1
                if changed > 500:
                    return True
    return False


def exercise(args, server, sensor, qmp, out, root, verifier):
    key, phone = web["open_browser"](qmp, out, root, verifier, args.phone)
    for char in f"https://{HOST}/":
        key(*{".": ("dot",), ":": ("shift", "semicolon"), "/": ("slash",)}.get(char, (char,)))
    key("ret")
    serial = root / "serial.log"

    def snap(name):
        path = out / f"camera-{name}.ppm"
        qmp.call("screendump", filename=str(path))
        return gui_fixture.gui["read_ppm"](path)

    def wait(name, condition):
        until = time.monotonic() + 160
        while time.monotonic() < until:
            if sensor.error:
                raise sensor.error
            if "/error" in server.seen:
                snap("error")
                raise RuntimeError("website rejected the capture")
            gui_fixture.gui["disk_sync_count"](serial)
            result = condition()
            if result:
                return result
            time.sleep(.35)
        snap(name+"-timeout")
        raise TimeoutError(f"{name}, paths={server.seen}, camera requests={len(sensor.requests)}")

    def tap(position):
        if phone:
            phone.tap(*position)
        else:
            gui_fixture.touch(qmp, *position)

    wait("page", lambda: "/" in server.seen)
    button = wait("permission", lambda: allow_button(snap("permission")))
    if sensor.requests:
        raise RuntimeError("camera read before consent")
    print("Permission", button, flush=True)
    tap(button)
    wait("capture", lambda: "/live" in server.seen)
    sensor.wait(4, serial)
    button = wait("live", lambda: stop_button(snap("live")))
    print("Live", button, flush=True)
    before = snap("preview")
    sensor.wait(len(sensor.requests)+4, serial)
    after = snap("motion")
    if not preview_changed(before, after, button[1]):
        raise RuntimeError("preview did not advance")
    tap(button)
    wait("revocation", lambda: "/ended" in server.seen)
    reads = len(sensor.requests)
    gui_fixture.gui["wait_for_gui_cycles"](serial, 5)
    snap("stopped")
    if reads < 4 or len(sensor.requests) != reads:
        raise RuntimeError("sensor still active after revocation")
    sensor.report("camera", 0)
    print("BROWSER_CAMERA_PASS", server.seen, reads, flush=True)


def run(args, directory, port=0, build=True):
    with (ThreadingHTTPServer(("127.0.0.1", port), Studio) as server,
          tempfile.TemporaryDirectory() as tmp,
          socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener):
        server.seen = []
        server.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server.context.minimum_version = ssl.TLSVersion.TLSv1_3
        server.context.set_alpn_protocols(["http/1.1"])
        server.context.load_cert_chain(directory / "valid.pem", directory / "valid.key")
        if build:
            env = dict(os.environ, ORBITA_HTTPS_PROXY_ADDR=f"10.0.2.2:{server.server_port}",
                       ORBITA_HTTPS_PROXY_HOSTS=HOST, ORBITA_HTTPS_PROXY_DER=str(directory / "ca.der"))
            features = "web-online-proxy" + (",phone" if args.phone else "")
            target = directory / "build"
            subprocess.run(["cargo", "kernel", "--locked", "--features", features,
                            "--target-dir", target], env=env, check=True, cwd=HERE.parent)
            args.efi = target / "x86_64-orbita-uefi/release/orbita-kernel.efi"
        path = Path(tmp) / "camera.sock"
        listener.bind(str(path))
        listener.listen(1)
        listener.settimeout(60)
        sensor = camera["Source"]()
        sensor.motion = True
        worker = threading.Thread(target=sensor.serve, args=(listener,), daemon=True)
        host = threading.Thread(target=server.serve_forever, daemon=True)
        host.start()
        worker.start()
        try:
            gui_fixture.run(args, lambda *params: exercise(args, server, sensor, *params),
                            network=True, portrait=args.phone, cpus=2, devices=(
                                "-device", "virtio-serial-pci,id=handset,max_ports=4",
                                "-chardev", f"socket,id=cam,path={path},server=off",
                                "-device", "virtserialport,bus=handset.0,nr=3,name=org.orbita.camera.v1,chardev=cam",
                            ))
        finally:
            server.shutdown()
            host.join(timeout=3)
            worker.join(timeout=3)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--phone", action="store_true")
    cli = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="orbita-site-camera-") as folder:
        home = Path(folder).resolve()
        tls["certificates"](home)
        run(cli, home)
