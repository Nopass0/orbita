"""Failure details must be closed numeric observations of one stopped job."""
import json
import unittest

import desktop_failure as failure
from test_desktop_release import LOAD, EXIT, WINDOW, TRIAL

ROW = ("usb-failure: pid=2 error=1 calls=1930 unsupported=1 children=1 clients=0 protocol=0 "
       "commits=0 opened=4 used=4 opens=4 read=0 mapped=44655040 terminal=2 "
       "recent=1/1/0/1 errors=1/257/2/3 files=1/1/0")
EVENTS = " missing=3/444/1 child_fault=3/1/4/2/1/5/0/0/0 main_fault=1/1/2/0/0/5/1/5/14"
FAULT = EXIT.replace("exit=1 ", "exit=139 ")


def parse(text):
    return failure.parse(text, dict(pid=2))


class LaunchStop(unittest.TestCase):
    def test_first_missing_uses_an_independent_history_and_two_owners(self):
        old = parse(ROW)
        self.assertNotIn("missing", old)
        observe = TRIAL["observe"]
        wire = ROW + EVENTS
        self.assertEqual(observe("", LOAD + wire), {"pid": 2, "mapping_ms": 17})
        job = observe("", LOAD + wire + "\n" + FAULT)
        data = job["failure"]
        self.assertEqual({k: data[k] for k in old}, old)
        self.assertEqual(data["missing"], dict(role="child_main", number=444, phase="before_client"))
        self.assertEqual(data["child_fault"], dict(role="child_main", phase="before_client",
                         kind="page_missing", vector=14, access="write", target="low_page", stack="other"))
        self.assertEqual(data["main_fault"]["kind"], "general_protection_idt3")
        self.assertEqual(data["main_fault"]["vector"], 13)
        self.assertEqual(data["main_fault"]["last_stderr"], dict(level="Fatal", domain="Ipc", reason="Pipe"))
        self.assertNotIn("last_stderr", data["child_fault"])
        self.assertIsNone(parse(wire.replace("3/444/1", "1/512/0"))["missing"]["number"])
        for text in (wire + "\n" + FAULT, LOAD + wire + "\n" + WINDOW,
                     LOAD + wire + "\n" + wire + "\n", LOAD + WINDOW + wire + "\n",
                     LOAD + wire.replace("pid=2", "pid=3") + "\n" + FAULT):
            with self.assertRaises(ValueError):
                observe("", text)

    def test_explicit_exit_139_without_a_hardware_fault(self):
        wire = (ROW.replace("error=1", "error=0").replace("terminal=2", "terminal=0")
                .replace("unsupported=1", "unsupported=0").replace("children=1", "children=0")
                + " missing=- child_fault=- main_fault=-")
        data = TRIAL["observe"]("", LOAD + wire + "\n" + FAULT)["failure"]
        self.assertTrue(all(data[k] is None for k in failure.EVENTS))
        for invalid in (wire + " extra=0", wire.replace("main_fault=-", "main_fault=1/1/2/0/0/5/0/0/0"),
                        wire.replace("missing=-", "missing=1/303/1")):
            with self.assertRaises(ValueError):
                parse(invalid)

    def test_inconsistent_or_private_fields_are_not_returned(self):
        wire = ROW + EVENTS
        for a, b in (
            ("3/444/1", "3/025/1"), ("3/444/1", "1/513/1"), ("3/444/1", "1/444/2"),
            ("3/444/1", "0/444/1"), ("3/444/1", "-"), ("children=1", "children=0"),
            ("child_fault=3", "child_fault=1"), ("child_fault=3/1/4/2/1/5/0/0/0", "child_fault=-"),
            ("main_fault=1", "main_fault=2"), ("1/1/2/0/0/5", "1/1/2/3/0/5"),
            ("1/1/2/0/0/5", "1/1/9/0/0/5"), ("1/1/2/0/0/5", "1/1/2/0/0/3"),
            ("3/1/4/2/1/5", "3/1/4/2/0/5"), ("3/1/4/2/1/5", "3/1/4/0/5/5"),
            ("1/5/14", "1/5/0"), ("1/5/14", "1/20/1"), ("1/5/14", "1/1/20"),
            ("1/5/14", "1/2/private-name"), ("1/5/14", "1/2/18446744073709551615"),
            (" missing=", "  missing="), (" missing=", " note="),
        ):
            with self.assertRaises(ValueError) as err:
                parse(wire.replace(a, b))
            self.assertNotIn("private-name", str(err.exception))
        for suffix in (" missing=-", EVENTS.rsplit(" ", 1)[0], EVENTS + " more=1",
                       EVENTS + "x" * 900, EVENTS[:-3]):
            with self.assertRaises(ValueError):
                parse(ROW + suffix)

    def test_only_fixed_failure_classes_and_confirmed_phases(self):
        wire = ROW.replace("terminal=2", "terminal=3").replace("clients=0", "clients=1")
        wire += EVENTS.split(" main_fault=")[0] + " main_fault=2/3/"
        for fields, name, vector in (
            ("1/0/0/5", "invalid_opcode", 6), ("3/0/0/1", "general_protection", 13),
            ("5/3/5/5", "page_protection", 14), ("6/0/0/5", "other_exception", None),
            ("7/3/0/0", "page_denied", None), ("8/0/0/0", "unclassified_kill", None),
        ):
            data = parse(wire + fields + "/0/0/0")["main_fault"]
            self.assertEqual((data["kind"], data["vector"]), (name, vector))
            self.assertEqual((data["role"], data["phase"]), ("primary_worker", "configured"))
            self.assertNotIn("last_stderr", data)
            self.assertNotIn("49177", json.dumps(data))
        with self.assertRaises(ValueError):
            parse(wire.replace("main_fault=2/3", "main_fault=2/4") + "1/0/0/5/0/0/0")

    def test_maximum_size_remains_within_the_existing_record_limit(self):
        longest = failure.PREFIX + " ".join(f"{k}={failure.MASK}" for k in failure.COUNTERS)
        for key, entry, count in (("recent", "4/512/255/255", 12),
                                  ("errors", "4/512/255/255", 8), ("files", "7/9/10", 8)):
            longest += f" {key}=" + ",".join([entry] * count)
        longest += " missing=4/512/4 child_fault=4/4/5/3/5/5/4/19/19 main_fault=2/4/5/3/5/5/4/19/19"
        self.assertLessEqual(len(longest), 896)
