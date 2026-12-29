"""Replay validated counter shapes without a network request or a real hostname."""
from unittest import TestCase, main

from web_origins import diagnostics, request_refusals


PAGE = ("web-online: scripts 3000000 2 published 0\n"
        "web-online: page 3000100 2 busy 534 127 5 15 0 0 0 0\n")
ROW = "web-online: request-refusals 2 "


def counts(headers=5, posts=3, accepted=0):
    # Same request counts as the separate Twitch run, with no attribution
    # to a particular cause until a new worker reports a mask.
    values = [6, 0, 8, 0, 0, headers, 0, 0, 0, 0, 0, 3] + [0] * 8
    values += [0, posts, 0, 0, accepted, posts-accepted, 0, 0, 0]
    return "web-online: requests-profile 2 " + " ".join(map(str, values)) + "\n"


class RequestRefusalTests(TestCase):
    def test_replay_requires_the_new_marker(self):
        before = diagnostics(PAGE + counts())
        self.assertNotIn("request_refusals", before)
        out = diagnostics(PAGE + counts() + ROW + "8\r\n" + ROW + "136\n")
        self.assertEqual(out.pop("request_refusals"), {"headers": ["language"], "post": ["cross_origin"]})
        self.assertEqual(out, before)

    def test_all_eight_reasons_are_cumulative_and_document_local(self):
        rows = "".join(ROW + str((1 << n) - 1) + "\n" for n in range(1, 9))
        sample = diagnostics(PAGE + counts() + rows + ROW.replace(" 2 ", " 20 ") + "999")
        self.assertEqual(sample["request_refusals"], {
            "headers": ["accept", "range", "content_type", "language", "other"],
            "post": ["incompatible_options", "invalid_destination", "cross_origin"],
        })

    def test_invalid_or_unauthorized_markers_disclose_nothing(self):
        for invalid in ("", "0001", "0", "-1", "1.0", "256", "65535", "1 private", "2 3",
                        "2\n" + ROW + "2", "3\n" + ROW + "1", "1\n" + ROW + "3 private"):
            result = diagnostics(PAGE + counts() + ROW + invalid)
            self.assertNotIn("request_refusals", result)
            self.assertNotIn("private", repr(result))
        for doc in (0, -1, 1 << 64):
            self.assertIsNone(request_refusals(counts() + ROW + "1", doc))

    def test_no_future_counters_stale_documents_or_unrelated_requests(self):
        for report in (ROW + "16\n" + counts(), counts(1) + ROW + "3\n" + counts(),
                       counts(0) + ROW + "8", counts(posts=0) + ROW + "128",
                       counts(posts=3, accepted=3) + ROW + "128", counts(posts=1) + ROW + "192",
                       counts() + ROW + "3\n" + counts(1),
                       counts() + ROW.replace(" 2 ", " 20 ") + "1",
                       counts() + ROW + "8\nweb-online: page 3000300 3 busy 5 0 0 0 0 0 0 0\n"):
            self.assertNotIn("request_refusals", diagnostics(PAGE + report))


if __name__ == "__main__":
    main()
