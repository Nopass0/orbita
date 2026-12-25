"""Build defaults, Windows worker accounting and cross-process serialization."""
from pathlib import Path
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

from build_budget import resources, queue


class BudgetTests(unittest.TestCase):
    def test_small_machines_and_busy_desktops_use_one_worker(self):
        for total, available, cpus in ((4096, 1700, 4), (32768, 4300, 24), (65536, 40000, 2)):
            limit, workers = resources({}, total, available, cpus)
            self.assertEqual(workers, 1)
            self.assertLessEqual(limit, 6144)

    def test_large_desktops_do_not_scale_to_every_core(self):
        self.assertEqual(resources({}, 32768, 18000, 32), (6144, 2))
        self.assertEqual(resources({"ORBITA_BUILD_MB": "3100"}, 32768, 20000, 16),
                         (3100, 1))
        self.assertEqual(resources({"CARGO_BUILD_JOBS": "1"}, 65536, 17000, 8), (6144, 1))

    def test_reject_bad_settings_before_build(self):
        for env in ({"ORBITA_BUILD_MB": "30"}, {"ORBITA_BUILD_MB": "6G"},
                    {"CARGO_BUILD_JOBS": "0"}, {"CARGO_BUILD_JOBS": "too much"}):
            with self.assertRaises(ValueError):
                resources(env, 32000, 16000, 16)

    def test_nested_worker_environment_and_exit_status(self):
        env = dict(os.environ, ORBITA_BUILD_MB="2048", CARGO_BUILD_JOBS="1")
        env.pop("RAYON_NUM_THREADS", None)
        env.pop("RUST_TEST_THREADS", None)
        # Use a private queue even when the entire test suite is run under the wrapper.
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        script = Path(tmp.name, "scripts", "build_budget.py")
        script.parent.mkdir()
        shutil.copyfile(Path(__file__).with_name("build_budget.py"), script)
        result = subprocess.run([sys.executable, str(script),
                                 "--", sys.executable, "-c",
                                 "import os,sys; print(os.environ['CARGO_BUILD_JOBS'], "
                                 "os.environ['RUST_TEST_THREADS'], os.environ['RAYON_NUM_THREADS']);"
                                 "sys.exit(7)"], capture_output=True, text=True, env=env)
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertIn("1 1 1", result.stdout)
        if os.name == "nt" and "no Windows memory cap" not in result.stderr:
            self.assertIn("peak build commit", result.stdout)
            self.assertIn("/ 2048 MiB", result.stdout)

    def test_second_builder_waits_for_first_and_does_not_leave_a_stale_lock(self):
        with tempfile.TemporaryDirectory() as tmp:
            lock = Path(tmp, "lock")
            code = ("from build_budget import queue, Path; import sys\n"
                    "print('ready', flush=True)\n"
                    "with queue(Path(sys.argv[1])): print('acquired', flush=True)")
            with queue(lock):
                child = subprocess.Popen([sys.executable, "-c", code, str(lock)],
                                         cwd=Path(__file__).parent, text=True,
                                         stdout=subprocess.PIPE)
                self.assertEqual(child.stdout.readline().strip(), "ready")
                with self.assertRaises(subprocess.TimeoutExpired):
                    child.wait(timeout=0.1)
            out, _ = child.communicate(timeout=10)
            self.assertIn("acquired", out)
            self.assertEqual(child.returncode, 0)
            with queue(lock):
                pass


if __name__ == "__main__":
    unittest.main()
