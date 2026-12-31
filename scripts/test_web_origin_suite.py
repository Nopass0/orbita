"""Run the public navigation loop with local command doubles only."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import textwrap
import unittest

WORKFLOW = (Path(__file__).resolve().parents[1] / ".github/workflows/browser-origins.yml").read_text()
START = "      - name: Check cold navigations"
LOOP = textwrap.dedent(WORKFLOW.split(START, 1)[1].split("        run: |\n", 1)[1].split("\n      - name:", 1)[0])
STUBS = r'''
bash() { echo kvm; }
timeout() {
    local site='' output='' mode='' recording=0 click=0
    while (($#)); do
        case "$1" in
            --origin-site) shift; site=$1 ;;
            --out) shift; output=$1 ;;
            --origins|--watch-pages) mode=$1 ;;
            --record-navigation) recording=1 ;;
            --watch-button) click=1 ;;
        esac
        shift
    done
    echo "$mode/$site/$recording/$click" >> observed
    if [[ $site == "$LIMIT" ]]; then
        mkdir -p "$output"
        printf '{"status": 429}\n' > "$output/origins.json"
        return 1
    fi
}
'''


@unittest.skipUnless(shutil.which("bash"), "GitHub Actions uses bash on Linux")
class BrowserSuite(unittest.TestCase):
    def run_suite(self, selection="suite", limit="", button=False, record=True, result=0):
        with tempfile.TemporaryDirectory() as root:
            dest = Path(root) / "observed"
            env = dict(os.environ, LIMIT=limit, WATCH_SELECTION=selection,
                       WATCH_BUTTON=str(button).lower(), RECORD_NAVIGATION=str(record).lower())
            run = subprocess.run(["bash", "-c", STUBS + LOOP], env=env, cwd=root,
                                 text=True, capture_output=True, timeout=15)
            self.assertEqual(run.returncode, result, run.stdout + run.stderr)
            return dest.read_text().splitlines() if dest.exists() else []

    def test_cold_sites_are_independent_even_after_a_rate_limit(self):
        self.assertIn("  cancel-in-progress: false", WORKFLOW)
        self.assertEqual(self.run_suite("separate", "youtube", result=1), [
            "--watch-pages/youtube/1/0", "--watch-pages/twitch/1/0"])
        self.assertEqual(self.run_suite("twitch"), ["--watch-pages/twitch/1/0"])

    def test_full_suite_preserves_transitions_unless_rate_limited(self):
        self.assertEqual(self.run_suite(record=False),
                         [f"--{mode}/{site}/0/0" for mode in ("origins", "watch-pages")
                          for site in ("youtube", "twitch", "both")])
        self.assertEqual(self.run_suite(limit="twitch", result=1),
                         [f"--{mode}/{site}/1/0" for mode in ("origins", "watch-pages")
                          for site in ("youtube", "twitch")])

    def test_button_stays_youtube_only_and_invalid_modes_do_not_start(self):
        for selection in ("suite", "youtube"):
            self.assertEqual(self.run_suite(selection, button=True), ["--watch-pages/youtube/1/1"])
        for selection in ("twitch", "separate"):
            self.assertEqual(self.run_suite(selection, button=True, result=2), [])
        self.assertEqual(self.run_suite("other", result=2), [])
