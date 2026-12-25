#!/usr/bin/env python3
"""Boot an isolated, temporary server EFI and test the client over real TLS.

Requires OpenSSL, nightly Rust and the same Linux tools as qemu-server.py.
No certificates or private keys are installed. The probe cannot use an
arbitrary host name. Its target directory and ESP never enter the bundle.
"""

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def openssl(directory, *args):
    subprocess.run(["openssl", *args], cwd=directory, check=True)


def leaves(directory):
    for name, ip in (("wrong", "10.0.2.102"), ("valid", "10.0.2.101")):
        openssl(directory, "req", "-new", "-newkey", "ec", "-pkeyopt",
                "ec_paramgen_curve:prime256v1", "-nodes", "-keyout", f"{name}.key",
                "-out", f"{name}.csr", "-subj", f"/CN={ip}")
        (directory / "extensions").write_text(
            f"basicConstraints=critical,CA:FALSE\nsubjectAltName=IP:{ip}\n"
            "keyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n",
            encoding="ascii")
        openssl(directory, "x509", "-req", "-in", f"{name}.csr", "-CA", "ca.pem",
                "-CAkey", "ca.key", "-CAcreateserial", "-out", f"{name}.pem",
                "-days", "1", "-extfile", "extensions")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--qemu", default=os.getenv("QEMU_BIN", "qemu-system-x86_64"))
    parser.add_argument("--virtio-rng", action="store_true",
                        help="force the guest PCI entropy path and check behavior without the device")
    for opt in ("code", "vars"):
        parser.add_argument("--ovmf-" + opt, default=os.getenv(
            "ORBITA_VM_OVMF_" + opt.upper(), f"/usr/share/OVMF/OVMF_{opt.upper()}_4M.fd"))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="orbita-https-") as work:
        directory = Path(work).resolve()
        openssl(directory, "req", "-x509", "-newkey", "ec", "-pkeyopt",
                "ec_paramgen_curve:prime256v1", "-nodes", "-keyout", "ca.key",
                "-out", "ca.pem", "-subj", "/CN=Temporary Orbita Interop CA",
                "-addext", "basicConstraints=critical,CA:TRUE", "-days", "1")
        openssl(directory, "x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der")
        leaves(directory)
        build = directory / "build"
        features = "server,orbita-net/https-probe"
        if args.virtio_rng:
            features += ",virtio-rng-probe"
        subprocess.run(["cargo", "kernel", "--locked", "--features", features, "--target-dir", build],
                       cwd=ROOT, check=True,
                       env=dict(os.environ, ORBITA_HTTPS_PROBE_DER=str(directory / "ca.der")))
        for mode in (("virtio", "missing") if args.virtio_rng else ("auto",)):
            subprocess.run([sys.executable, "-B", ROOT / "scripts/qemu-server.py",
                            "--qemu", args.qemu, "--ovmf-code", args.ovmf_code,
                            "--ovmf-vars", args.ovmf_vars, "--out", directory / mode,
                            "--efi", build / "x86_64-orbita-uefi/release/orbita-kernel.efi",
                            "--entropy", mode, "--tls-dir", directory], check=True)


if __name__ == "__main__":
    main()
