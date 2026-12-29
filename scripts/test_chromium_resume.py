"""Fixed-label stop diagnostics for the offline Chromium and Yandex probes."""
import unittest

from test_chromium_window import BOOT, START, FIRST, STOP, PROOF, check, probe


def failure(tail):
    before, job = STOP.split("desktop job ")
    return (BOOT + START + FIRST + before + "linux: Wayland stopped: cannot resume " + tail
            + "\r\ndesktop job " + job.replace("exit=0", "exit=139"))


class Resume(unittest.TestCase):
    def test_family_tail_is_not_a_primary_thread_claim_or_success_signal(self):
        result = check(failure("calls M257/2 C10/13(WritableCode) T?/?x255 W1 errors M257/2 T?/?x255"), PROOF)
        self.assertEqual(result["resume_activity"], {
            "calls": ["M257/2", "C10/13(WritableCode)", "T?/?x255", "W1"],
            "errors": ["M257/2", "T?/?x255"],
        })
        self.assertEqual(result["runtime_category"], "context_resume")
        self.assertFalse(result["passed"])
        self.assertEqual(check(failure("calls errors"), PROOF)["resume_activity"], {"calls": [], "errors": []})

    def test_reject_unknown_oversized_or_unscoped_records(self):
        for tail in ("ip=0x1234 sp=0xabcd", "callsM1 errors", "calls M1 errorsW1/2",
                     "calls M1 errors errors", "calls M1 /home/private errors",
                     "calls \tM1 errors", "calls W1 errors secret", "calls W512 errors",
                     "calls M1/134 errors", "calls W1 errors W1", "calls M1/13(Filter) errors",
                     "calls W1 errors " + "W3/2 " * 16 + "W3/2", "calls" + " M1"*33 + " errors"):
            with self.subTest(tail=tail):
                result = check(failure(tail), PROOF)
                self.assertNotIn("resume_activity", result)
                self.assertNotIn("private", str(result))
                self.assertFalse(result["passed"])
        log = failure("calls M1 errors")
        line = "linux: Wayland stopped: cannot resume calls M1 errors\r\n"
        for malformed in (line + log, log + line, log.replace(line, "") + line,
                          log.replace("exit=139", "exit=130"), log.replace("pid=7 ap", "pid=6 ap"),
                          log.replace("Wayland stop elapsed", "Wayland stale elapsed")):
            self.assertNotIn("resume_activity", check(malformed, PROOF))

    def test_static_stderr_subsystems_only(self):
        for source, category in (
            ("wayland_buffer_manager_host.cc", "wayland_display"),
            ("wayland_window.cc", "wayland_display"),
            ("node_controller.cc", "ipc_channel"),
            ("platform_shared_memory_region_posix.cc", "shared_memory"),
            ("render_process_host_impl.cc", "renderer_host"),
            ("context_provider_command_buffer.cc", "graphics_compositor"),
            ("process_singleton_posix.cc", "profile_lock"),
            ("file_posix.cc", "posix_files"),
            ("bus.cc:408] Failed to connect to the bus", "dbus"),
            ("base.cc:12] pthread_create failed", "thread_start"),
            ("base.cc:12] Fatal error in v8::Value", "v8_fatal"),
            ("out_of_scope_wayland_window.cc", "unclassified"),
            ("invalid ORBIMG library", "orbita_module"),
            ("invalid ELF header", "image_header"),
            ("Dart_LoadELF_Memory", "dart_snapshot"),
            ("Dart_LoadELF_private", "unclassified"),
            ("bus.cc", "unclassified"),
        ):
            details = {}
            footer = failure("calls M1 errors").partition("desktop job ")[2].strip()
            data = (f"stderr  [1:2:123.456:ERROR:{source}:5] /home/private\n{footer}").encode()
            self.assertEqual(probe["diagnostic"](failure("calls M1 errors"), data, details), category)
            self.assertNotIn("private", str(details))
            self.assertEqual(details["stderr_diagnostics"][0]["severity"], "error")

    def test_access_class_and_mode_are_closed_sets_without_path_or_return_content(self):
        classify = probe["child_activity"]
        labels = ("AccessExec/Program", "AccessRead/ProgramData", "Access/ProgramDir", "Access/Install",
                  "AccessWrite/Profile", "AccessMixed/UserCache", "Access/Release", "AccessRead/Temporary")
        self.assertEqual(classify(",".join(labels)), {"lookups": list(labels)})
        for target in ("Binary", "Library", "Shared", "Config", "Runtime", "Persistent", "Home",
                       "ProgramPresent", "ProgramAlternate", "ProgramCodec", "ProgramGraphics",
                       "ProgramLibrary", "SystemPresent", "SystemAlternate", "SystemCodec",
                       "SystemGraphics", "SystemLibrary", "LibraryDirectory", "LibraryData",
                       "UserData", "ProcOther", "Device", "Other"):
            lookup = "Access/" + target
            self.assertEqual(classify(lookup), {"lookups": [lookup]})
        for raw in ("Open/Program", "AccessFile/Other", "Metadata/UserCache", "Access/ProgramDir/secret",
                    "Access/SystemAlternate=private", "Metadata/ProgramLibrary", "Open/LibraryData",
                    "AccessRead/Home-secret", "Access/Release=version", "Access/Private", "AccessRead//tmp",
                    "Access/Home," + ",".join(labels)):
            self.assertIsNone(classify(raw))

    def test_pointer_marks_are_optional_and_never_substitute_for_a_page_response(self):
        base = failure("calls M1 errors")
        line = ("linux: Wayland pointer stop press=Drained at_press=1 release=Drained at_release=1 "
                "first_commit=2 accepted_commit=4\r\n")
        def add(value):
            return base.replace("linux: Wayland stopped:", value + "linux: Wayland stopped:")
        row = check(add(line), PROOF)
        self.assertFalse(row["passed"])
        self.assertEqual(row["pointer_activity"], dict(
            press="Drained", at_press=1, release="Drained", at_release=1, first_commit=2, accepted_commit=4))
        self.assertNotIn("pointer_activity", check(base, PROOF))
        for state in ("Missing", "Queued", "Sent", "Drained"):
            end = 0 if state == "Missing" else 2
            text = (f"linux: Wayland pointer stop press=Drained at_press=1 release={state} at_release={end} "
                    "first_commit=0 accepted_commit=0\r\n")
            self.assertEqual(check(add(text), PROOF)["pointer_activity"]["release"], state)
        for log in (line + base, base + line, add(line + line),
                    add(line).replace("linux: Wayland stop elapsed", "linux: Wayland running elapsed"),
                    add(line).replace("frames=4", "frames=1"),
                    *(add(line.replace(old, new)) for old, new in (
                        ("release=Drained", "release=Sent"), ("press=Drained", "press=Sent"),
                        ("at_press=1", "at_press=2"), ("at_press=1", "at_press=0"),
                        ("at_release=1", "at_release=0"), ("first_commit=2", "first_commit=1"),
                        ("first_commit=2", "first_commit=0"), ("accepted_commit=4", "accepted_commit=5"),
                        ("accepted_commit=4", "accepted_commit=1"), ("release=Drained", "release=Missing"),
                        ("press=Drained", "press=private"), ("\r", " /home/private\r")))):
            row = check(log, PROOF)
            self.assertFalse(row["passed"])
            self.assertNotIn("pointer_activity", row)
            self.assertNotIn("private", str(row))

    def test_primary_role_is_separate_from_leaf_group_call_history(self):
        killed = "Orbita OS: user-mode fault - killing process, kernel continues\r\n"
        tail = ("calls M21/2 C3 errors M21/2 primary_fault=Worker lookups=Access/Other"
                " unix_control=Rights,None group=Primary calls=1 main_calls=1 recent M21/2"
                " errors M21/2 main=Ready deadline=0 ready=2 futex=0 poll=0 epoll=0"
                " read=0 write=0 child=0 signal=0 sleep=0 other=0 timed=0")
        log = failure(tail).replace("linux: Wayland stop ", killed + "linux: Wayland stop ")
        row = check(log, PROOF)
        sample = row["resume_activity"]
        self.assertEqual(sample["calls"][-1], "C3")
        self.assertEqual(sample["primary_fault"]["role"], "Worker")
        self.assertEqual(sample["primary_fault"]["lookups"], ["Access/Other"])
        self.assertEqual(sample["primary_fault"]["unix_control"], ["Rights", "None"])
        self.assertEqual(sample["primary_fault"]["group"]["recent"], ["M21/2"])
        self.assertFalse(row["passed"])
        for malformed in (log.replace(killed, ""), log.replace("Worker", "pid=22"),
                          log.replace("group=Primary", "group=PrivateInit"),
                          log.replace("Access/Other", "Open/local-file"),
                          log.replace("ready=2", "ready=1"), log.replace("ready=2", "ready=0"),
                          log.replace("recent M21", "recent C21"), log.replace("timed=0", "timed=0 /private")):
            self.assertNotIn("resume_activity", check(malformed, PROOF))

    def test_pinned_library_slots_belong_only_to_the_last_local_access(self):
        classify = probe["child_activity"]
        for slot in ("1", "64", "Unlisted"):
            for parent in ("Indexed", "Unindexed"):
                text = f"Metadata/System,Access/ProgramLibrary package_library={slot}/{parent}"
                result = classify(text)
                self.assertEqual(result["package_library"], dict(
                    slot=None if slot == "Unlisted" else int(slot), parent_indexed=parent == "Indexed"))
                self.assertEqual(result["lookups"][-1], "Access/ProgramLibrary")
        for prefix in ("none", "Open/Other", "Access/SystemLibrary", "Access/ProgramData",
                       "Access/ProgramLibrary,Metadata/System"):
            self.assertIsNone(classify(prefix + " package_library=1/Indexed"))
        for field in ("0/Indexed", "65/Indexed", "01/Indexed", "Unknown/Indexed", "1/private",
                      "1/Indexed /private", "1/Indexed package_library=1/Indexed", "libx.so/Indexed"):
            self.assertIsNone(classify("Access/ProgramLibrary package_library=" + field))

    def test_primary_completed_io_identifies_only_vetted_module_slots_and_fixed_signal_states(self):
        trap = "Orbita OS FAULT: #GP general protection rip=0xABCD err=0x1a cs=0x2b rsp=0xDEAD\r\n"
        killed = "Orbita OS: user-mode fault - killing process, kernel continues\r\n"
        tail = ("calls M257 M8 M0 M3 M1 errors primary_fault=Main lookups=Open/Other"
                " group=Primary calls=5 main_calls=5 recent M0 M3 M1 errors"
                " main=Ready deadline=0 ready=1 futex=0 poll=0 epoll=0"
                " read=0 write=0 child=0 signal=0 sleep=0 other=0 timed=0")
        main = (" main_io=Open/Library/Done@6/Indexed,Seek/Library/Start@6/Indexed,"
                "Read/Library/Full@6/Indexed,Write/Error/Full sigtrap=Handler/Unblocked")
        def record(text):
            return failure(text).replace("linux: Wayland stop ", trap + killed + "linux: Wayland stop ")
        legacy = check(record(tail), PROOF)
        self.assertNotIn("main_io", legacy["resume_activity"]["primary_fault"])
        sample = check(record(tail + main), PROOF)
        self.assertEqual(sample["stop_source"], "primary_cpu_idt3")
        self.assertFalse(sample["passed"])
        observation = sample["resume_activity"]["primary_fault"]
        self.assertEqual(observation["sigtrap"], dict(disposition="Handler", blocked=False))
        self.assertEqual(observation["main_io"][2], dict(
            op="Read", target="Library", outcome="Full", package_library=dict(slot=6, parent_indexed=True)))
        self.assertEqual(observation["main_io"][-1], dict(op="Write", target="Error", outcome="Full"))
        no_io = check(record(tail + " main_io=none sigtrap=Default/Blocked"), PROOF)
        self.assertEqual(no_io["resume_activity"]["primary_fault"]["main_io"], [])
        self.assertEqual(no_io["resume_activity"]["primary_fault"]["sigtrap"],
                         dict(disposition="Default", blocked=True))
        for bad in (tail + main + main, tail + main.replace("Full", "private"),
                    tail + main.replace("Library", "/home/private"), tail + main.replace("@6/", "@65/"),
                    tail + main.replace("@6/", "@06/"), tail + main.replace("Library", "Other"),
                    tail + main.replace("Error/Full", "Error/Eof"), tail + main.replace("Start", "Eof"),
                    tail + main.replace("Read", "Map"), tail + main.replace("Handler", "Handler=0xDEAD"),
                    tail + main.replace("Done", "Short"), tail + main.replace("sigtrap=", "sigtrap=private"),
                    tail.replace("main_calls=5", "main_calls=3") + main,
                    tail.replace("=Main", "=Worker").replace("ready=1", "ready=2") + main,
                    tail + main.replace("Unblocked", "Unknown"), tail + main.split(" sigtrap")[0]):
            row = check(record(bad), PROOF)
            for key in ("resume_activity", "stop_source"):
                self.assertNotIn(key, row)
            self.assertNotIn("private", str(row))
        parse = probe["primary_stream"]
        valid = ["Read/Library/Eof@Unlisted/Unindexed", "Pread/Image/Short", "Write/Terminal/Empty",
                 "Map/Resource/Done", "Seek/Other/Later", "Write/Event/Full"]
        self.assertEqual(len(parse(",".join(valid) + " sigtrap=Ignored/Blocked")["main_io"]), 6)
        self.assertIsNone(parse(",".join(valid * 2) + " sigtrap=Ignored/Blocked"))

    def test_primary_stop_is_supported_by_the_cpu_record_independently_of_file_lookups(self):
        trap = "Orbita OS FAULT: #GP general protection rip=0xABCD err=0x1a cs=0x2b rsp=0xDEAD\r\n"
        killed = "Orbita OS: user-mode fault - killing process, kernel continues\r\n"
        def record(call, errors, lookup):
            tail = (f"calls {call} errors{errors} primary_fault=Main lookups={lookup}"
                    f" group=Primary calls=1 main_calls=1 recent {call} errors{errors}"
                    " main=Ready deadline=0 ready=1 futex=0 poll=0 epoll=0"
                    " read=0 write=0 child=0 signal=0 sleep=0 other=0 timed=0")
            return failure(tail).replace("linux: Wayland stop ", trap + killed + "linux: Wayland stop ")
        missing = record("M21/2", " M21/2", "Access/ProgramLibrary package_library=3/Indexed")
        unrelated = record("M202", "", "none")
        denied = record("M21/13", " M21/13", "AccessExec/ProgramPresent package_library=1/Indexed")
        for raw in (missing, unrelated, denied):
            row = check(raw, PROOF)
            self.assertEqual(row["stop_source"], "primary_cpu_idt3")
            self.assertFalse(row["passed"])
            self.assertNotIn("ABCD", str(row))
            self.assertNotIn("DEAD", str(row))
        self.assertEqual(check(missing, PROOF)["resume_activity"]["primary_fault"]["package_library"],
                         dict(slot=3, parent_indexed=True))
        for bad in (missing.replace(trap, ""), missing.replace(killed, ""), missing.replace(trap, trap * 2),
                    missing.replace(trap, trap + killed + trap), missing.replace("0x1a", "0x0"),
                    missing.replace("0x2b", "0x8"), missing.replace("0xABCD", "/private"),
                    missing.replace("exit=139", "exit=0"), missing.replace("3/Indexed", "99/Indexed"),
                    missing.replace("0xDEAD", "0xDEAD /private")):
            result = check(bad, PROOF)
            self.assertNotIn("stop_source", result)
            self.assertNotIn("private", str(result))
