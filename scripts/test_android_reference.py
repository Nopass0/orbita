"""Android SDK results must never grant permission to install an APK."""
from contextlib import redirect_stderr
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import upstream_apps as apps


class Reference(unittest.TestCase):
    signer = Path("/sdk/build-tools/36.0.0/apksigner")
    apk = Path("unsigned input.apk")
    cert = "a" * 64
    ok = f"""Verifies
Verified using v1 scheme (JAR signing): true
Verified using v2 scheme (APK Signature Scheme v2): true
Verified using v3 scheme (APK Signature Scheme v3): true
Number of signers: 1
Signer #1 certificate DN: CN=private
Signer #1 certificate SHA-256 digest: {cert}
Signer #1 key algorithm: RSA
Signer #1 key size (bits): 2048
"""

    def read(self, accepted=True, output=None, rc=0):
        record = dict(signature_verified=accepted)
        if accepted:
            record["certificate_sha256"] = self.cert
        result = SimpleNamespace(stdout=self.ok if output is None else output, stderr="private", returncode=rc)
        with patch.object(apps.subprocess, "run", return_value=result) as run:
            summary = apps.android_reference(self.apk, self.signer, record)
            self.assertEqual(run.call_args.args[0],
                             [self.signer, "verify", "--verbose", "--print-certs", self.apk])
            self.assertEqual(run.call_args.kwargs["timeout"], 120)
        self.assertNotIn("private", str(summary))
        self.assertNotIn(self.cert, str(summary))
        return summary

    def test_report_only_contains_reviewed_codes_and_no_claimed_identity(self):
        text = 'Error: "APK v2 unverified, RSA 1024 bits outside the 2048–4096 policy"\n'
        self.assertEqual(apps.android_rejection(text), dict(reason_code="key_policy", claimed_rsa_bits=1024))
        for label, code in (("NoV2", "missing_v2"), ("Invalid", "inconsistent"), ("Unsupported", "unsupported")):
            self.assertEqual(apps.android_rejection(f'Error: "APK v2 unverified, {label}"'), {"reason_code": code})
        for bad in ("", text + "extra", text * 2, text.replace("1024", "123456"),
                    text.replace("1024", "-1"), "Error: /tmp/path"):
            self.assertFalse(apps.android_rejection(bad))

    def test_positive_control_compares_full_digest(self):
        self.assertEqual(self.read(), dict(status="verified", v2=True, bits=2048,
                                           algorithm="RSA", certificate_match=True))
        self.assertFalse(self.read(output=self.ok.replace(self.cert, "b" * 64))["certificate_match"])
        self.assertEqual(self.read(rc=1), {"status": "not_verified"})
        self.assertFalse(self.read(output=self.ok.replace("): true", "): false"))["v2"])

    def test_unsupported_key_can_never_supply_an_orbita_identity(self):
        reference = self.read(False, self.ok.replace("2048", "1024"))
        self.assertEqual(reference, dict(status="verified", v2=True, bits=1024, algorithm="RSA"))

    def test_duplicate_or_malformed_fields_are_not_independent_evidence(self):
        for bad in ("", self.ok * 2, self.ok.replace("signers: 1", "signers: 2"),
                    self.ok.replace(self.cert, self.cert[:-1]), self.ok.replace("2048", "2048x"),
                    self.ok + "Signer #1 key size (bits): 2048\n",
                    self.ok.replace("algorithm: RSA", "algorithm: CN=private")):
            with self.subTest(label=bad[:15]), self.assertRaises(ValueError):
                self.read(output=bad)

    def invoke(self, orbita, sdk, *, changed=False):
        with TemporaryDirectory() as tmp:
            out = Path(tmp) / "report.json"

            def download(url, hosts, path, limit):
                path.write_bytes(b"input")
                return {"sha256": sha256(b"input").hexdigest()}

            def reference(path, tool, inspected):
                if changed:
                    path.write_bytes(b"changed")
                return sdk

            with patch.object(apps, "download", side_effect=download), \
                    patch.object(apps, "android", return_value={"status": "manifest_only"}), \
                    patch.object(apps, "verify_android", return_value=orbita), \
                    patch.object(apps, "android_reference", side_effect=reference):
                code = apps.main(["telegram-android", "--report", str(out), "--apksigner", str(self.signer)])
            report = json.loads(out.read_text())
            self.assertFalse(report["launched"])
            return code, report

    def test_sdk_success_does_not_override_local_policy(self):
        rc, report = self.invoke({"signature_verified": False}, self.read(False))
        self.assertEqual(rc, 1)
        self.assertEqual(report["inspection"]["status"], "manifest_only")
        self.assertNotIn("certificate_sha256", report["inspection"])
        self.assertEqual(report["inspection"]["android_sdk"]["status"], "verified")

    def test_same_file_and_signer_required_when_reference_selected(self):
        orbita = {"signature_verified": True, "certificate_sha256": self.cert}
        self.assertEqual(self.invoke(orbita, self.read())[0], 0)
        for result in (self.read(rc=1), dict(self.read(), certificate_match=False),
                       dict(self.read(), v2=False)):
            self.assertEqual(self.invoke(orbita, result)[0], 1)
        rc, report = self.invoke(orbita, self.read(), changed=True)
        self.assertEqual(rc, 1)
        self.assertIn("changed", report["reason"])

    def test_sdk_path_is_explicit_and_limited_to_android(self):
        for app, tool in (("yandex", str(self.signer)), ("telegram-android", "apksigner")):
            with self.assertRaises(SystemExit), redirect_stderr(StringIO()):
                apps.main([app, "--report", "unused", "--apksigner", tool])
