"""Replay validated counter shapes without a network request or a real hostname."""
from unittest import TestCase, main

from web_origins import diagnostics, header_detail, post_outcomes, request_refusals


PAGE = ("web-online: scripts 3000000 2 published 0\n"
        "web-online: page 3000100 2 busy 534 127 5 15 0 0 0 0\n")
ROW = "web-online: request-refusals 2 "
FIRST = "web-online: request-first-header 2 "
POST = "web-online: post-outcomes 2 "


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

    def test_header_detail_requires_the_first_matching_report_and_known_code(self):
        prefix = counts() + ROW + "16\n"
        suffix = FIRST + "69\n"
        coarse = {"headers": ["other"], "post": []}
        result = request_refusals(prefix + suffix + FIRST.replace(" 2 ", " 20 ") + "0", 2)
        self.assertEqual(result, {**coarse, "first_header": {"group": "session", "reason": "blocked"}})
        # Unknown or late details cannot alter the existing coarse reasons.
        for sample in [prefix + suffix * 2, suffix + prefix, prefix + "other\n" + suffix,
                       counts() + prefix + suffix, counts(0) + suffix + prefix + suffix,
                       prefix + FIRST + "69 extra\n", prefix + FIRST + "69.0\n",
                       prefix + FIRST + "069", prefix + FIRST + "9", prefix + FIRST + "65",
                       prefix + FIRST + "0", prefix + FIRST + "999",
                       prefix + FIRST + "65535", prefix + FIRST + "private",
                       prefix.replace(" 2 6 0 8 ", " 2 0 0 8 ") + suffix]:
            self.assertEqual(request_refusals(sample, 2), coarse)
        for mask in [1, 2, 4, 8, 16]:
            for code in range(1000):
                kind, why = divmod(code, 8)
                reason = header_detail(code, mask)
                permitted = ((kind in [1, 4, 5, 6, 7] and why in [1, 2, 3]) or
                             (kind == 2 and why in [1, 4]) or (kind == 3 and why == 4) or
                             (8 <= kind <= 15 and why == 5) or
                             (kind == 10 and why in [1, 2, 3, 4, 6, 7]))
                expected = permitted and mask == 1 << (min(kind, 5) - 1)
                self.assertEqual(bool(reason), expected, (mask, code))
                if reason:
                    self.assertEqual(set(reason), {"group", "reason"})

    def test_explicit_authorization_refines_only_its_own_anonymous_group(self):
        for code, reason in [(81, "value"), (82, "field_count"), (83, "byte_count"),
                             (84, "missing_value"), (85, "blocked"), (86, "insecure"), (87, "missing_token")]:
            self.assertEqual(header_detail(code, 16), {"group": "authorization", "reason": reason})
            self.assertIsNone(header_detail(code, 8))
        self.assertIsNone(header_detail(80, 16))

    def test_twitch_shape_with_three_post_outcomes_and_no_names_or_values(self):
        # Reproduce only the document counts, never infer these new reasons
        # from 200 responses for unrelated page resources.
        values = [7, 0, 9, 0, 0, 4, 0, 0, 0, 0, 0, 3] + [0] * 8
        values += [0, 3, 0, 0, 3, 0, 0, 0, 0]
        previous = PAGE + "web-online: requests-profile 2 " + " ".join(map(str, values)) + "\n" + ROW + "16\n"
        legacy = diagnostics(previous)
        self.assertNotIn("first_header", legacy["request_refusals"])
        self.assertNotIn("post_outcomes", legacy["request_profile"])
        current = diagnostics(previous + FIRST + "77\n" + POST + "1 0 0 0 0\n" + POST + "3 0 0 0 0\n")
        self.assertEqual(current["request_refusals"].pop("first_header"),
                         {"group": "device", "reason": "blocked"})
        self.assertEqual(current["request_profile"].pop("post_outcomes"),
                         {"delivered_2xx": 3, "delivered_other": 0, "body_rejected": 0,
                          "policy_rejected": 0, "transport_failed": 0})
        self.assertEqual(current, legacy)

    def test_post_results_require_prior_admissions_and_a_bounded_monotone_sequence(self):
        prefix = counts(0, 3, 3)
        one = POST + "0 1 0 0 0\n"
        two = POST + "0 1 0 1 0\n"
        three = POST + "0 1 0 1 1\n"
        self.assertEqual(list(post_outcomes(prefix + one + two + three, 2).values()), [0, 1, 0, 1, 1])
        for sample in (one + prefix, prefix + one * 2, prefix + two + one, prefix + three + counts(0),
                       prefix + one + POST + "1 0 0 1 1\n", prefix + POST + "0 0 0 0 0",
                       prefix + POST + "0 1 1 1 1\n", prefix + POST + "0 1 0 01 0",
                       prefix + POST + "0 1 0 1 0 extra", prefix + POST + "0 1 0 1",
                       prefix + POST + "0 1 0 1 4294967296", prefix + one.replace(" 2 ", " 23 ")):
            self.assertIsNone(post_outcomes(sample, 2))
        for doc in (0, -1, 1 << 64):
            self.assertIsNone(post_outcomes(prefix + one, doc))
        rows = "".join(POST + f"{n} 0 0 0 0\n" for n in range(1, 33))
        many = counts(0, 35, 35) + rows
        self.assertEqual(post_outcomes(many, 2)["delivered_2xx"], 32)
        self.assertIsNone(post_outcomes(many + POST + "33 0 0 0 0", 2))


if __name__ == "__main__":
    main()
