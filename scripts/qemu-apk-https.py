#!/usr/bin/env python3
"""Run the APK-to-browser journey with a private, temporary phone TLS probe.

The first APK is built from this repository. Its DEX asks the OS to open an
HTTPS address. The server can supply only the pinned, verified Android app.
The guest has no network device when that second app is actually launched.
The one-use trust anchor, guest image, key and deployment volume are temporary.
"""
from http.server import ThreadingHTTPServer
import os
from pathlib import Path
import runpy
import ssl
import subprocess
import tempfile
import threading

HERE = Path(__file__).resolve().parent
web = runpy.run_path(str(HERE / "qemu-apk-web.py"))
release, require = web["release"], web["require"]
tls = runpy.run_path(str(HERE / "qemu-https.py"))


class SecureDownload(web["Download"]):
    def setup(self):
        # QEMU opens guestfwd when it boots. Handshake in a worker, not on
        # the main accept loop, and wait for the real user action in DEX.
        self.request.settimeout(240)
        self.request = self.server.context.wrap_socket(self.request, server_side=True)
        super().setup()

    def do_GET(self):
        require(self.request.version() == "TLSv1.3", "expected TLS 1.3")
        require(self.request.selected_alpn_protocol() == "http/1.1", "expected HTTP/1.1")
        require(self.headers["Host"] == "10.0.2.101", "unexpected host")
        super().do_GET()


def certificates(folder):
    openssl = tls["openssl"]
    openssl(folder, "req", "-x509", "-newkey", "ec", "-pkeyopt",
            "ec_paramgen_curve:prime256v1", "-nodes", "-keyout", "ca.key",
            "-out", "ca.pem", "-subj", "/CN=Temporary Orbita APK interop CA",
            "-addext", "basicConstraints=critical,CA:TRUE", "-days", "1")
    openssl(folder, "x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der")
    tls["leaves"](folder)


def check(args, apk, folder):
    args.reboot = args.home_icon = True
    args.release = args.alias = args.jot = args.library = False
    with ThreadingHTTPServer(("127.0.0.1", 0), SecureDownload) as peer:
        peer.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        peer.context.minimum_version = ssl.TLSVersion.TLSv1_3
        peer.context.set_alpn_protocols(["http/1.1"])
        peer.context.load_cert_chain(folder / "valid.pem", folder / "valid.key")
        worker = threading.Thread(target=peer.serve_forever, daemon=True)
        worker.start()
        try:
            web["run"](args, web["links"], apk, tls_peer=peer)
        finally:
            peer.shutdown()
            worker.join(timeout=5)
        require(peer.delivered.is_set(), "no HTTPS download")
        print("X86_64_APK_HTTPS_TLS13_PASS")


def main():
    parser = release["arguments"](__doc__)
    parser.add_argument("--apk", type=Path, help="pinned Hello World Self-Aware v1.1.0 release")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    args = release["parse"](parser)
    if args.arm:
        parser.error("this isolated UEFI probe needs x86-64")
    if not args.download and (args.apk is None or args.apksig is None):
        parser.error("supply --apk and --apksig, or explicitly request --download")
    with tempfile.TemporaryDirectory(prefix="orbita-apk-https-") as work:
        folder = Path(work).resolve()
        apk = release["fixtures"](args, folder)
        if args.verify_only:
            return
        certificates(folder)
        build = folder / "build"
        subprocess.run(["cargo", "kernel", "--locked", "--features", "phone,orbita-net/https-probe",
                        "--target-dir", build], cwd=HERE.parent, check=True,
                       env=dict(os.environ, ORBITA_HTTPS_PROBE_DER=str(folder / "ca.der")))
        args.efi = build / "x86_64-orbita-uefi/release/orbita-kernel.efi"
        check(args, apk, folder)


if __name__ == "__main__":
    main()
