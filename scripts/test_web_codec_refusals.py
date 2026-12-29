"""Only the opt-in flags of the selected document may reach a report."""
from unittest import TestCase, main

from web_origins import codec_refusals, diagnostics


PAGE = ("web-online: scripts 3000000 2 published 0\n"
        "web-online: page 3000100 2 busy 534 127 5 15 0 0 0 0\n")
PROFILE = "web-online: requests-profile 2" + " 0" * 29 + "\n"
PLAYBACK = "web-online: playback 2 0 0 1 4 1 10" + " 0" * 10 + "\n"
ROW = "web-online: codec-refusals 2 "
REPORT = PAGE + PROFILE + PLAYBACK


class CodecRefusalTests(TestCase):
    def test_type_probes_do_not_imply_selection_or_playback(self):
        before = diagnostics(REPORT)
        data = REPORT + ROW + "2\r\n" + ROW + "32766\n" + ROW.replace(" 2 ", " 20 ") + "1\n"
        after = diagnostics(data)
        reasons = after.pop("codec_refusals")
        self.assertEqual(after, before)
        self.assertEqual(reasons["mse"], ["type_or_container", "webm_labels", "mp4_labels",
                                          "mp4_track_role"])
        self.assertEqual(reasons["decoding_info"], ["key_system", "realtime", "mixed_containers",
                                                    "audio_type", "audio_parameters", "video_type",
                                                    "frame_rate", "dimensions", "color_or_layers",
                                                    "codec_profile"])
        self.assertEqual(diagnostics(REPORT + ROW + "1")["codec_refusals"],
                         {"mse": ["codec_path_disabled"], "decoding_info": []})
        self.assertEqual(diagnostics(REPORT + ROW + "64")["codec_refusals"],
                         {"mse": [], "decoding_info": ["realtime"]})

    def test_absent_profiles_and_other_documents_are_not_evidence(self):
        for log in (REPORT, PAGE + PROFILE + ROW + "2", PAGE + PLAYBACK + ROW + "2",
                    REPORT + ROW.replace(" 2 ", " 20 ") + "2",
                    REPORT + ROW + "2\nweb-online: page 3000300 3 busy 5 0 0 0 0 0 0 0\n"):
            self.assertNotIn("codec_refusals", diagnostics(log))

    def test_unknown_stale_or_inconsistent_reports_are_discarded(self):
        for invalid in ("", "0", "0001", "-1", "1.0", "32768", "65535", "65536", "1 private",
                        "3 4", "99999999999999999999999999", "31", "2\n" + ROW + "2",
                        "2\n" + ROW + "1", "2\n" + ROW + "3 private"):
            result = diagnostics(REPORT + ROW + invalid)
            self.assertNotIn("codec_refusals", result)
            self.assertNotIn("private", repr(result))
        self.assertIsNone(codec_refusals(ROW + "64", 2, {"mse_unsupported": 9, "decoding_unsupported": 0}))

    def test_all_fifteen_cumulative_updates_are_bounded(self):
        playback = {"mse_unsupported": 5, "decoding_unsupported": 10}
        rows = "".join(ROW + str((1 << n) - 1) + "\n" for n in range(1, 16))
        sample = codec_refusals(rows, 2, playback)
        self.assertEqual(len(sample["mse"]), 5)
        self.assertEqual(len(sample["decoding_info"]), 10)
        for document in (0, -1, 1 << 64):
            self.assertIsNone(codec_refusals(rows.replace(" 2 ", f" {document} "), document, playback))


if __name__ == "__main__":
    main()
