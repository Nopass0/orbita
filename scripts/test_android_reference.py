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


class AttachmentReference(unittest.TestCase):
    line = ("Static APK reference only: min=23 dex=4 attach=super_only file=1 "
            "units=4 create_file=2 create_units=32 detail=application "
            "create_start=super create_prefix=3 create_next=invoke\n")
    digest = sha256(b"snapshot").hexdigest()

    def parse(self, line, **kwargs):
        result = SimpleNamespace(stdout=line, stderr=kwargs.get("stderr", ""),
                                 returncode=kwargs.get("returncode", 0))
        with patch.object(apps.subprocess, "run", return_value=result) as run:
            value = apps.android_attachment(Reference.apk, "reader", self.digest, 4)
        self.assertEqual(run.call_args.args[0],
                         ["reader", "--attachment-reference", self.digest, Reference.apk])
        self.assertEqual(run.call_args.kwargs["timeout"], 120)
        return value

    def test_both_multidex_libraries_and_argument_origins_are_distinct(self):
        self.assertEqual(self.parse(self.line), dict(min_sdk=23, dex_files=4, hook="super_only",
                         hook_dex=1, hook_units=4, on_create_dex=2, on_create_units=32, hook_detail="application",
                         on_create_start="super", on_create_prefix=3, on_create_next="invoke"))
        for name in ("androidx", "support"):
            for arg in ("self", "context"):
                tag = f"super_{name}_{arg}"
                line = self.line.replace("super_only", tag).replace("units=4", "units=7")
                self.assertEqual(self.parse(line)["hook"], tag)
        inherited = self.line.replace("super_only file=1 units=4", "inherited file=0 units=0")
        self.assertIsNone(self.parse(inherited.replace("application", "absent"))["hook_dex"])

    def test_attachment_detail_is_restricted_by_result_and_width(self):
        for owner in ("application", "context_wrapper", "local_parent"):
            line = self.line.replace("application", owner)
            self.assertEqual(self.parse(line)["hook_detail"], owner)
        other = self.line.replace("super_only", "other")
        for units, reason in [(4, "member"), (4, "owner"), (4, "dispatch"), (4, "registers"),
                              (4, "parameters"), (4, "tries"), (4, "tail"), (4, "access"),
                              (4, "multiple"), (7, "installer"), (11, "width"), (0, "no_code")]:
            line = other.replace("units=4", f"units={units}").replace("application", reason)
            self.assertEqual(self.parse(line)["hook_detail"], reason)
        for line in [self.line.replace("application", "owner"), self.line.replace(" detail=application", ""),
                     other, other.replace("application", "width"), other.replace("application", "installer"),
                     other.replace("application", "no_code"), other.replace("application", "private_symbol"),
                     other.replace("application", "owner\nsecret"), other.replace("application", "absent")]:
            with self.subTest(line=line), self.assertRaises(ValueError):
                self.parse(line)

    def test_create_prefix_requires_consistent_width_and_a_following_opcode(self):
        def sample(start, prefix, following, size=32, slot=2):
            return (self.line.replace("create_start=super", f"create_start={start}")
                    .replace("prefix=3", f"prefix={prefix}").replace("next=invoke", f"next={following}")
                    .replace("file=2", f"file={slot}").replace("units=32", f"units={size}"))

        for name, width, next_op in [("super", 3, "return"), ("receiver", 2, "branch"),
                                     ("receiver_context_super", 11, "static_write"),
                                     ("receiver_catch_super", 13, "static_read"), ("other", 0, "other")]:
            value = self.parse(sample(name, width, next_op))
            self.assertEqual((value["on_create_start"], value["on_create_prefix"], value["on_create_next"]),
                             (name, width, next_op))
            for args in [(name, width, next_op, width), (name, width + 1, next_op), (name, width, "absent")]:
                with self.subTest(args=args), self.assertRaises(ValueError):
                    self.parse(sample(*args))
        self.assertIsNone(self.parse(sample("inherited", 0, "absent", 0, 0))["on_create_dex"])
        self.assertEqual(self.parse(sample("other", 0, "unknown", 0))["on_create_start"], "other")
        for args in [("inherited", 0, "absent"), ("other", 0, "unknown", 0, 0), ("super", 3, "unknown"),
                     ("super", 3, "secret"), ("super", 3, "invoke\nsecret"), ("secret", 0, "branch"),
                     ("receiver", 2, "invoke", 3), ("receiver_context_super", 13, "return")]:
            with self.subTest(args=args), self.assertRaises(ValueError):
                self.parse(sample(*args))

    def test_opcode_categories_do_not_accept_operands_or_truncated_spans(self):
        base = self.line.replace("start=super", "start=other").replace("prefix=3", "prefix=0")
        for label, width in [("nop", 1), ("const", 1), ("monitor_enter", 1), ("new_instance", 2),
                             ("const_string", 2), ("field_read", 2), ("const_class", 2),
                             ("filled_array", 3), ("invoke_custom", 3), ("invoke_polymorphic", 4)]:
            line = base.replace("next=invoke", f"next={label}")
            with self.subTest(label=label):
                self.assertEqual(self.parse(line.replace("units=32", f"units={width}"))["on_create_next"],
                                 label)
                with self.assertRaises(ValueError):
                    self.parse(line.replace("units=32", f"units={width - 1}"))
        for untrusted in ("const_string_extra", "const_string 42", "new_instance private", "const_4",
                          "method_type\nprivate", "method_name"):
            with self.assertRaises(ValueError):
                self.parse(base.replace("next=invoke", f"next={untrusted}"))

    def test_no_ambiguous_output_untrusted_strings_or_impossible_code_spans(self):
        for bad in ["", self.line * 2, self.line.replace("file=1", "file=0"),
                    self.line.replace("dex=4", "dex=2"), self.line.replace("file=2", "file=5"),
                    self.line.replace("min=23", "min=4294967296"), self.line.replace("units=4", "units=7"),
                    self.line.replace("super_only", "private"), self.line.rstrip("\n"),
                    self.line.replace("super_only", "inherited"), self.line.replace("units=32", "units=9000000")]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                self.parse(bad)
        for extra in (dict(stderr="private"), dict(returncode=1)):
            with self.assertRaises(ValueError):
                self.parse(self.line, **extra)

    def run_job(self, *, local, sdk, changed=False):
        with TemporaryDirectory() as temp:
            report = Path(temp) / "report.json"

            def download(_, __, path, ___):
                path.write_bytes(b"snapshot")
                return {"sha256": self.digest}

            def inspect(args, **kwargs):
                self.assertEqual(args[1:3], ["--attachment-reference", self.digest])
                if changed:
                    args[-1].write_bytes(b"changed")
                return SimpleNamespace(stdout=self.line, stderr="", returncode=0)

            with patch.object(apps, "download", side_effect=download), \
                    patch.object(apps, "android", return_value={"status": "manifest_only", "dex_files": 4}), \
                    patch.object(apps, "verify_android", return_value={"signature_verified": local}), \
                    patch.object(apps, "android_reference", return_value=sdk), \
                    patch.object(apps.subprocess, "run", side_effect=inspect) as call:
                code = apps.main(["telegram-android", "--report", str(report), "--apksigner",
                                  str(Reference.signer), "--attachment-reference"])
            data = json.loads(report.read_text())
            self.assertFalse(data["launched"])
            return code, data, call.call_count

    def test_sdk_only_reference_never_overrides_orbita_rejection(self):
        sdk = dict(status="verified", v2=True, algorithm="RSA", bits=1024)
        code, data, calls = self.run_job(local=False, sdk=sdk)
        self.assertEqual((code, calls), (1, 1))
        self.assertEqual(data["reason"], "APK v2 signature was not accepted")
        self.assertEqual(data["inspection"]["attachment_reference"]["hook"], "super_only")
        self.assertEqual(data["inspection"]["status"], "manifest_only")
        self.assertIs(data["inspection"]["signature_verified"], False)
        self.assertNotIn("certificate_sha256", data["inspection"])
        code, data, calls = self.run_job(local=True, sdk=dict(sdk, certificate_match=True))
        self.assertEqual((code, calls), (0, 1))
        self.assertEqual(data["inspection"]["status"], "verified_v2")

    def test_sdk_failure_mismatch_or_changed_input_cannot_publish_a_hook(self):
        ok = dict(status="verified", v2=True, certificate_match=True)
        for sdk, changed in [(dict(ok, v2=False), False), (dict(ok, certificate_match=False), False),
                             (dict(status="not_verified"), False), (ok, True)]:
            code, data, calls = self.run_job(local=True, sdk=sdk, changed=changed)
            self.assertEqual((code, calls), (1, int(changed)))
            self.assertNotIn("attachment_reference", data["inspection"])
        with self.assertRaises(SystemExit), redirect_stderr(StringIO()):
            apps.main(["telegram-android", "--report", "unused", "--attachment-reference"])
