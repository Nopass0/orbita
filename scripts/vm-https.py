#!/usr/bin/env python3
"""Isolated HTTPS fixture for a trusted, direct-boot Orbita VM kernel.

All certificates, volumes and the restricted trust store live in a
temporary directory. Never install the probe kernel or CA in a bundle.
"""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile

import vm_smoke


ROOT = Path(__file__).resolve().parents[1]


def certificates(directory):
    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=directory, check=True)

    ec = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes"]
    openssl("req", "-x509", *ec, "-keyout", "ca.key", "-out", "ca.pem",
            "-subj", "/CN=Temporary Orbita VM Interop CA", "-days", "1",
            "-addext", "basicConstraints=critical,CA:TRUE")
    openssl("x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der")
    for name, domain in (("wrong", "wrong.orbita.test"), ("valid", vm_smoke.DOMAIN)):
        openssl("req", "-new", *ec, "-keyout", name + ".key",
                "-out", name + ".csr", "-subj", "/CN=" + domain)
        (directory / "extensions").write_text(
            "basicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:" + domain +
            "\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n",
            encoding="ascii")
        openssl("x509", "-req", "-in", name + ".csr", "-CA", "ca.pem",
                "-CAkey", "ca.key", "-CAcreateserial", "-out", name + ".pem",
                "-days", "1", "-extfile", "extensions")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    vm_smoke.options(parser)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="orbita-direct-https-") as work:
        directory = Path(work).resolve()
        certificates(directory)
        build = directory / "build"
        subprocess.run(["cargo", "kernel", "--locked", "--features", "orbita-net/https-probe",
                        "--target-dir", build], cwd=ROOT, check=True,
                       env=dict(os.environ, ORBITA_HTTPS_PROBE_DER=str(directory / "ca.der")))
        vm_smoke.exercise(args, build / vm_smoke.EFI, directory, tls=directory)


if __name__ == "__main__":
    main()
