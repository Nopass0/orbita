"""Test the diagnostic trace parser. No APK code and no guest entry."""
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from subprocess import CompletedProcess
from unittest.mock import patch
import runpy
import sys
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    probe = runpy.run_path(str(HERE / "qemu-apk-contract.py"))
finally:
    sys.path.pop(0)


def event(arm, pid, values):
    size, calls, steps = values
    value = f"code={size} calls={calls} steps={steps}"
    if arm:
        return "ARM64 APK EL0 " + value
    return f"native: Android ring3 pid={pid} {value} elapsed_ms=1"


def lines(arm, level, providers=False):
    records = ["Orbita Phone ARM64 EL1", probe["arm_fixture"].READY] if arm else ["UEFI entry reached"]
    records += [
        "APK stream Install elapsed_ms=Some(100) result=Ok(None)",
        event(arm, 7, (118856 if arm else 90174, 4575, 7582)),
        "APK stream Open elapsed_ms=Some(3) result=Ok(Some(ApplicationEntered { providers: 4, method: 9446, pending: 12854 }))",
        "APK prologue refused File unavailable in this home",
        event(arm, 8, (118856 if arm else 90174, 4575, 7582) if providers else (8932 if arm else 6561, 88, 113)),
    ]
    expected = probe["expected"](arm, level, providers, sample=4_294_967_298 if providers else None)
    return records + ["APK prologue " + line for line in expected]


class Contract(unittest.TestCase):
    def test_application_clock_checks_both_words_and_the_native_source_range(self):
        sample = probe["clock_sample"]
        line = "field=791 startTime=Long({})"
        maximum = (2**64-1)//1_000_000
        for value in (0, 1, 4_294_967_298, maximum):
            self.assertEqual(sample([line.format(value)]), value)
        for value in ("-1", "+1", "01", "0.1", " 1", maximum+1, 2**64):
            with self.assertRaises(RuntimeError):
                sample([line.format(value)])
        with self.assertRaises(RuntimeError):
            sample([line.format(0)]*2)

    def test_el0_second_budget_is_confined_to_the_verified_event(self):
        fixture = probe["arm_fixture"]
        check = fixture.check_native
        signature = probe["stream"].installed_totals(True)
        record = event(True, 7, signature)
        log = "\n".join([fixture.READY, record, record])
        self.assertGreater(signature[2], 4096)
        with self.assertRaises(RuntimeError):
            check(log)
        with redirect_stdout(StringIO()):
            check(log, application_event=(*signature, 2392, 3019))
        for groups in [(), (2392,), (2392, 0), (2392, 4097), (2392, 1), (2392, 3019, 1)]:
            with self.assertRaises(RuntimeError):
                check(log, application_event=(*signature, *groups))
        for prior in (0, 4097, signature[2] - 4097):
            with self.assertRaises(RuntimeError):
                check(log, application_event=(*signature, prior))
        for delta in ((4, 0, 0), (0, 1, 0), (0, 0, 1)):
            changed = tuple(a + b for a, b in zip(signature, delta))
            with self.assertRaises(RuntimeError):
                check(log, application_event=(*changed, 2392, 3019))

    def test_application_budget_checks_the_verified_continuation_on_both_native_targets(self):
        read = probe["application_budget"]
        record = "Application budget prior=4096 used=4096 limit=4096"
        self.assertEqual(read([record], 8192), {"before": 4096, "used": 4096, "limit": 4096})
        continuation = "Application continuation prior=8192 used=12 limit=4096"
        self.assertEqual(read([record, continuation], 8204)["continuation"], 12)
        for records, total in [
                ([record, continuation], 8192), ([record, continuation, continuation], 8204),
                ([record, continuation.replace("8192", "8193")], 8204),
                ([record, continuation.replace("used=12", "used=0")], 8192),
                ([record, continuation.replace("used=12", "used=4097")], 12289),
                ([], 0), ([record]*2, 8192), ([record], 8191),
                ([record.replace("prior=4096", "prior=4097")], 8193),
                ([record.replace("used=4096", "used=4097")], 8193),
                ([record.replace("limit=4096", "limit=8192")], 8192),
                ([record.replace("used=4096", "used=0")], 4096),
                ([record.replace("used=4096", "used=18446744073709551616")], 4096)]:
            with self.assertRaises(RuntimeError):
                read(records, total)
        for level in (19, 20):
            reports = []
            for arm in (False, True):
                text = "\n".join(lines(arm, level, True))
                with redirect_stdout(StringIO()):
                    report = probe["validate"](text, arm, level, True)
                budget = report["application_budget"]
                self.assertEqual(budget, {"before": 2392, "used": 3019, "limit": 4096,
                                          "continuation": report["steps"] - 5411})
                reports.append(budget)
                original = f"prior=2392 used={budget['used']}"
                shifted = f"prior=2391 used={budget['used'] + 1}"
                self.assertIn(original, text)
                with self.assertRaises(RuntimeError):
                    probe["validate"](text.replace(original, shifted), arm, level, True)
            self.assertEqual(reports[0], reports[1])

    def test_map_cpu_sample_matches_the_configured_guest(self):
        for arm in (False, True):
            start = 1 if arm else 2
            rows = lines(arm, 19, True)
            log = "\n".join(rows)
            original = f"cpus={start} field=951"
            self.assertEqual(log.count(original), 1)
            for cpus in (1, 2, 3, 4):
                updated = log.replace(original, f"cpus={cpus} field=951")
                result = probe["validate"](updated, arm, 19, True, cpus=cpus)
                self.assertEqual(result["available_processors"], cpus)
                with self.assertRaises(RuntimeError):
                    probe["validate"](updated, arm, 19, True, cpus=cpus % 4 + 1)
            for wrong in ("0", "-1", "+1", "01", "1.0", " 1", "2147483648"):
                with self.assertRaises(RuntimeError):
                    probe["validate"](log.replace(original, f"cpus={wrong} field=951"), arm, 19, True)
            row = next(r for r in rows if " map_init " in r)
            with self.assertRaises(RuntimeError):
                probe["validate"](log + "\n" + row, arm, 19, True)

    def test_disk_after_attach_has_only_the_original_signed_binding(self):
        check = probe["base"]["check_installation"]
        name = (probe["PACKAGE"] + ".ref").encode() + b"\0"
        receipt = probe["stream"].receipt(probe["APK"], probe["CERT"], probe["PACKAGE"])

        def response(data, code=0, error=b""):
            return CompletedProcess([], code, stdout=data, stderr=error)

        with patch("subprocess.run") as run:
            for installed, listing in ((False, response(b"")), (False, response(b"", 3)),
                                       (True, response(name))):
                run.side_effect = [listing, response(receipt)]
                check("verifier", "disk", installed=installed)
            for installed, listing, binding in (
                    (False, response(name), response(receipt)),
                    (False, response(b"", 3, b"error"), response(receipt)),
                    (True, response(b"", 3), response(receipt)),
                    (True, response(name, 3), response(receipt)),
                    (True, response(name + b".storage\0"), response(receipt)),
                    (True, response(name.rstrip(b"\0")), response(receipt)),
                    (True, response(name), response(receipt, 1)),
                    (True, response(name), response(receipt, error=b"error")),
                    (True, response(name), response(receipt[:-1]))):
                run.side_effect = [listing, binding]
                with self.assertRaises(RuntimeError):
                    check("verifier", "disk", installed=installed)

    def test_phone_attach_returns_before_a_distinct_explicit_contract(self):
        for arm in (False, True):
            for level in (19, 20):
                log = "\n".join(lines(arm, level))
                with redirect_stdout(StringIO()):
                    result = probe["validate"](log, arm, level)
                self.assertEqual(result["platform_sdk"], 0)
                self.assertEqual(result["ordinary_attach_api"], 19)
                self.assertEqual(result["ordinary_initialized_providers"], 4)
                self.assertEqual(result["ordinary_pending_providers"], 0)
                self.assertEqual(result["ordinary_guest_open_ms"], 3)
                self.assertEqual(result["diagnostic_attach_api"], level)
                self.assertEqual(result["entered_methods"], 13)
                self.assertEqual(result["completed_methods"], 13)
                self.assertIs(result["application_on_create_entered"], False)
                self.assertIs(result["application_on_create_returned"], False)
                self.assertIsNone(result["application_pending_method"])
                self.assertIsNone(result["application_budget"])
                self.assertIs(result["ordinary_application_on_create_entered"], True)
                self.assertIs(result["ordinary_application_on_create_returned"], False)
                self.assertEqual(result["calls"], 88)
                self.assertEqual(result["steps"], 113)
                self.assertEqual(result["pending_providers"], 4)
                self.assertEqual(result["provider_xml"], "res/xml/provider_paths.xml")
                self.assertEqual(result["declared_roots"], 4)
                self.assertEqual(result["provider_methods_compiled"], 3)
                self.assertEqual(result["provider_code_bytes"], 568 if arm else 400)
                self.assertFalse(result["provider_invoked"])
                self.assertEqual(result["uri_grants"], 0)
                self.assertFalse(result["application_on_create"])
                self.assertFalse(result["activity"])

    def test_signed_parser_returns_all_four_roots_and_reads_metadata_using_the_fourth_provider_context(self):
        for arm in (False, True):
            for level in (19, 20):
                text = "\n".join(lines(arm, level, True))
                with redirect_stdout(StringIO()):
                    result = probe["validate"](text, arm, level, True)
                self.assertEqual(result["entered_methods"], 344)
                self.assertEqual(result["completed_methods"], 338)
                self.assertIs(result["application_on_create_entered"], True)
                self.assertIs(result["application_on_create_returned"], False)
                self.assertEqual(result["application_callback_bytes"], 3632 if arm else 2573)
                self.assertEqual(result["application_pending_method"], [1, 12854])
                self.assertEqual(result["settings_initializer"], [1, 9492])
                self.assertIs(result["settings_initializer_returned"], True)
                self.assertEqual(result["settings_open"], [1, 105])
                self.assertEqual(result["settings_boolean_queries"], 0)
                self.assertIs(result["application_resumed"], True)
                self.assertEqual(result["logger_initializer"], [1, 9897])
                self.assertTrue(result["logger_initialized"])
                self.assertEqual(result["logger_initializer_bytes"], 136 if arm else 106)
                self.assertEqual(result["logger_stores"], 2)
                self.assertEqual(result["message_call"], [1, 9902])
                self.assertEqual(result["message_delegate"], [1, 9910])
                self.assertEqual(result["message_linked_targets"], [[4, 23110], [4, 22336]])
                self.assertEqual(result["message_bytes"], 628 if arm else 447)
                self.assertEqual(result["singleton_getter"], [1, 9913])
                self.assertEqual(result["singleton_constructor"], [1, 9898])
                self.assertEqual(result["singleton_stores"], 9)
                self.assertEqual(result["singleton_bytes"], 972 if arm else 723)
                self.assertEqual(result["log_init"], [1, 9916])
                self.assertEqual(result["log_init_bytes"], 2528 if arm else 1748)
                self.assertEqual(result["log_init_locale"], [1, 221])
                self.assertEqual(result["log_init_pattern"], [1, 14074])
                self.assertEqual(result["log_init_targets"], [[4, 32927], [4, 32910], [4, 22324]])
                self.assertEqual(result["format_initializers"], [[4, 32905], [4, 33086]])
                self.assertEqual(result["format_initializer_bytes"], 256 if arm else 184)
                self.assertEqual(result["map_initializer"], [2, 4126])
                self.assertEqual(result["map_initializer_bytes"], 2588 if arm else 1864)
                self.assertEqual(result["available_processors"], 1 if arm else 2)
                self.assertEqual(result["map_cpu_field"], [2, 951])
                self.assertEqual(result["map_serial_fields"], 3)
                self.assertEqual(result["atomic_returns"], [[2, 4233], [2, 4226], [2, 4234]])
                self.assertEqual(result["atomic_bytes"], 1452 if arm else 1062)
                self.assertEqual(result["atomic_field"], [2, 975])
                self.assertEqual(result["map_atomic_field"], [2, 959])
                self.assertTrue(result["map_initializer_returned"])
                self.assertEqual(result["map_member_offsets"], [[969, 56], [971, 72], [961, 8], [962, 16], [864, 8]])
                self.assertEqual(result["map_array_layout"], {"base": 8, "scale": 8, "shift": 3})
                self.assertEqual(result["map_capacity_argument"], 7)
                self.assertEqual(result["map_constructor"], [2, 4128])
                self.assertEqual(result["map_constructor_bytes"], 1324 if arm else 1162)
                self.assertEqual(result["map_size_helper"], [2, 4181])
                self.assertEqual(result["map_size_control"], 16)
                self.assertTrue(result["cache_initializer_returned"])
                self.assertEqual(result["cache_static_field"], [4, 43014])
                self.assertEqual(result["cache_next_allocation"], [4, 6145])
                self.assertEqual(result["cache_constructors"], [[4, 32902], [4, 33087]])
                self.assertEqual(result["cache_constructor_bytes"], 228 if arm else 165)
                self.assertEqual(result["cache_member"], [4, 43015])
                self.assertEqual(result["map_constructor_returns"], 3)
                self.assertTrue(result["format_initializer_returned"])
                self.assertEqual(result["format_static_field"], [4, 42934])
                self.assertEqual(result["format_next_call"], [4, 32927])
                self.assertEqual(result["formatter_entries"], [
                    [4, 32927], [4, 33093], [4, 33083], [2, 4152], [4, 33085], [2, 4178], [4, 32903],
                    [4, 32904], [4, 32906], [4, 32907], [4, 33058], [2, 4128], [2, 4181], [4, 33059],
                    [4, 33076], [4, 33078], [4, 33079], [4, 33081], [4, 33040], [4, 33079], [4, 33000],
                    [4, 33079], [4, 33035], [4, 33036], [4, 33079], [4, 33000], [4, 33079], [4, 33081],
                    [4, 33005], [4, 33079], [4, 33000], [4, 33079], [4, 33081], [4, 33040], [4, 33079],
                    [4, 33000], [4, 33079], [4, 33081], [4, 33040], [4, 33079], [4, 33000], [4, 33079],
                    [4, 33081], [4, 33040], [4, 33079], [4, 33000], [4, 33079], [4, 33081], [4, 33005],
                    [4, 33008], [4, 33002], [4, 33043], [4, 33002], [4, 33043], [4, 33002], [4, 33043],
                    [4, 33002], [4, 33008], [4, 33002], [4, 33039], [4, 33002], [4, 33043], [4, 32970],
                    [4, 32943], [4, 32954], [4, 32960], [4, 32959], [4, 32945], [4, 32954], [4, 32960],
                    [4, 32959], [4, 32954], [4, 32960], [4, 32959], [4, 32954], [4, 32960], [4, 32959],
                    [4, 32954], [4, 32960], [4, 32959], [4, 32954], [4, 32960], [4, 32959], [4, 32954],
                    [4, 32960], [4, 32959], [4, 32954], [4, 32960], [4, 32959], [4, 32954], [4, 32960],
                    [4, 32959], [4, 32947], [4, 32954], [4, 32960], [4, 32959], [4, 32949], [4, 32954],
                    [4, 32960], [4, 32959], [4, 32954], [4, 32960], [4, 32959], [4, 32954], [4, 32960],
                    [4, 32959], [4, 32954], [4, 32960], [4, 32959], [4, 32954], [4, 32960], [4, 32959],
                    [4, 32972], [4, 32991], [4, 32988], [4, 32988], [4, 32951], [4, 32960], [4, 32959],
                    [4, 32955], [4, 32993], [4, 32953],
                    *([[4, 32988], [4, 32952], [4, 32973], [4, 32978],
                       [4, 32988], [4, 32951], [4, 32960], [4, 32959],
                       [4, 32955], [4, 32993], [4, 32953]] * 5),
                    [4, 32988], [4, 32952], [4, 32973], [4, 32978], [4, 32955], [4, 32993],
                    [2, 4165],
                ])
                self.assertEqual(result["formatter_bytes"], 41388 if arm else 33609)
                self.assertEqual(result["formatter_arguments"], {"pattern": 14074, "locale": 221})
                self.assertEqual(result["formatter_zone_returned"], [4, 6455])
                self.assertEqual(result["formatter_allocation"], [4, 6174])
                self.assertEqual(result["formatter_key_returned"], [4, 33083])
                self.assertEqual(result["formatter_key_member"], [4, 43012])
                self.assertEqual(result["formatter_get_reference"], [4, 6521])
                self.assertEqual(result["formatter_get_entered"], [2, 4152])
                self.assertEqual(result["formatter_table_field"], [2, 970])
                self.assertEqual(result["formatter_hash_reference"], [2, 9355])
                self.assertEqual(result["formatter_hash_returned"], [4, 33085])
                self.assertEqual(result["formatter_hash_elements"], [-1552315004, 70702, 3117319])
                self.assertEqual(result["formatter_hash"], 1249588365)
                self.assertEqual(result["formatter_spread_returned"], [2, 4178])
                self.assertEqual(result["formatter_spread"], 1249607414)
                self.assertEqual(result["formatter_table_word"], 0)
                self.assertEqual(result["formatter_get_returned"], [2, 4152])
                self.assertEqual(result["formatter_create_reference"], [4, 33088])
                self.assertEqual(result["formatter_constructors"], [[4, 32906], [4, 32907]])
                self.assertEqual(result["formatter_class"], [4, 6146])
                self.assertEqual(result["formatter_super"], [4, 6124])
                self.assertEqual(result["formatter_printer_class"], [4, 6173])
                self.assertEqual(result["printer_class_returned"], [4, 33058])
                self.assertEqual(result["printer_cache_field"], [4, 43004])
                self.assertEqual(result["printer_state_fields"], [43007, 43009, 43005])
                self.assertEqual(result["printer_pattern_entered"], [4, 33078])
                self.assertEqual(result["pattern_symbol_arrays"], [2, 13, 13, 8, 8, 2])
                self.assertEqual(result["pattern_switch_keys"], 21)
                self.assertEqual(result["pattern_utf16_length"], 23)
                self.assertEqual(result["pattern_returned_token"], [4, 33079])
                self.assertEqual(result["pattern_token_indices"], [1, 2, 4, 5, 9, 10, 12, 13, 15, 16, 18, 19, 22])
                self.assertEqual(result["pattern_token_initials"], [100, 39, 77, 39, 121, 39, 72, 39, 109, 39, 115, 39, 83])
                self.assertEqual(result["pattern_token_lengths"], [2, 2, 2, 2, 4, 2, 2, 2, 2, 2, 2, 2, 3])
                self.assertEqual(result["pattern_returned_number"], [4, 33081])
                self.assertEqual(result["pattern_number_arguments"], [[5, 2], [1, 4], [11, 2], [12, 2], [13, 2], [14, 3]])
                self.assertEqual(result["pattern_number_constructor"], [4, 33040])
                self.assertEqual(result["pattern_number_field"], [4, 42996])
                self.assertEqual(result["pattern_rules_added"], 13)
                self.assertEqual(result["pattern_literal_constructor"], [4, 33000])
                self.assertEqual(result["pattern_literal_field"], [4, 42977])
                self.assertEqual(result["pattern_month_field"], [4, 42995])
                self.assertEqual(result["pattern_month_returned"], [4, 33035])
                self.assertEqual(result["pattern_padded_constructor"], [4, 33005])
                self.assertEqual(result["printer_pattern_returned"], [4, 33078])
                self.assertEqual(result["printer_rule_count"], 13)
                self.assertEqual(result["printer_estimates"], [4, 1, 2, 1, 2, 1, 2, 1, 4, 1, 2, 1, 2])
                self.assertEqual(result["printer_maximum"], 24)
                self.assertEqual(result["printer_returns"], [[4, 33076], [4, 33059]])
                self.assertEqual(result["formatter_printer_field"], [4, 42936])
                self.assertEqual(result["parser_class_request"], [4, 6156])
                self.assertEqual(result["parser_initializer_entered"], [4, 32970])
                self.assertEqual(result["parser_locale_field"], [4, 42955])
                self.assertEqual(result["parser_locale"], ["ja", "JP", "JP"])
                self.assertEqual(result["parser_regex_request"], [4, 6659])
                self.assertEqual(result["parser_regex_length"], 96)
                self.assertEqual(result["parser_regex_returned"], [4, 6659])
                self.assertEqual(result["parser_regex_program"], {"alternatives": 23, "groups": 1, "atoms": 30})
                self.assertEqual(result["parser_cache_slots"], 17)
                self.assertEqual(result["parser_strategy_request"], [4, 6147])
                self.assertEqual(result["parser_initializer_returned"], [4, 32970])
                self.assertEqual(result["parser_strategy_values"], [1, 2, 1, 3, 4, 6, 5, 8, 11, 11, 10, 10, 12, 13, 14])
                self.assertEqual(result["parser_constructor_returns"], 49)
                self.assertEqual(result["parser_constructor_entered"], [4, 32972])
                self.assertEqual(result["parser_calendar_calls"], [6229, 6382, 6268, 6235, 6227])
                self.assertEqual(result["parser_century_fields"], [42966, 42974])
                self.assertEqual(result["parser_init_requested"], [4, 32991])
                self.assertEqual(result["parser_init_entered"], [4, 32991])
                self.assertEqual(result["parser_matcher_calls"], [6662, 6645, 6641])
                self.assertEqual(result["parser_region_utf16"], [0, 23])
                self.assertEqual(result["parser_group_utf16"], [0, 2])
                self.assertEqual(result["parser_current_field"], [4, 42967])
                self.assertEqual(result["parser_strategy_requested"], [4, 32988])
                self.assertEqual(result["parser_strategy_returns"], 13)
                self.assertEqual(result["parser_strategy_field"], [4, 42950])
                self.assertEqual(result["parser_region_calls"], [6636, 6650, 6649])
                self.assertEqual(result["parser_next_region_utf16"], [2, 23])
                self.assertEqual(result["parser_next_group_utf16"], [2, 3])
                self.assertEqual(result["parser_literal_field"], [4, 42938])
                self.assertEqual(result["parser_next_field"], [4, 42970])
                self.assertEqual(result["parser_add_regex_requested"], [4, 32961])
                self.assertEqual(result["parser_add_regex_targets"], [[4, 32955], [4, 32952]])
                self.assertEqual(result["parser_digit_call"], [4, 5398])
                self.assertEqual(result["parser_literal_count"], 6)
                self.assertEqual(result["parser_array_field"], [4, 42975])
                self.assertEqual(result["parser_array_size"], 7)
                self.assertEqual(result["parser_regex_units"], 100)
                self.assertEqual(result["parser_compile_generated_requested"], [4, 6659])
                self.assertEqual(result["parser_compile_generated_returned"], [4, 6659])
                self.assertEqual(result["parser_generated_shape"], [7, 20])
                self.assertEqual(result["parser_generated_field"], [4, 42971])
                self.assertEqual(result["parser_init_returned"], [4, 32991])
                self.assertEqual(result["parser_ctor_returned"], [4, 32972])
                self.assertEqual(result["formatter_parser_stored"], [4, 42935])
                self.assertEqual(result["formatter_returned_methods"], [
                    [4, 32907], [4, 32906], [4, 32904], [4, 32903],
                ])
                self.assertEqual(result["formatter_insert_requested"], [4, 6522])
                self.assertEqual(result["map_insert_entered"], [2, 4165])
                self.assertTrue(result["map_only_if_absent"])
                self.assertEqual(result["map_put_val_requested"], [2, 4166])
                self.assertEqual(result["map_put_val_returned"], [2, 4166])
                self.assertEqual(result["map_init_table"], [2, 4156])
                self.assertEqual(result["map_bucket_read"], [2, 4180])
                self.assertEqual(result["map_node_constructed"], [2, 4059])
                self.assertEqual(result["map_bucket_swapped"], [2, 4133])
                self.assertEqual(result["map_add_count"], [2, 4132])
                self.assertEqual(result["map_table_length"], 16)
                self.assertEqual(result["map_bucket_index"], 6)
                self.assertEqual(result["formatter_lookup_returned"], [4, 33093])
                self.assertEqual(result["formatter_factory_returned"], [4, 32927])
                self.assertEqual(result["log_date_stored"], [1, 958])
                self.assertEqual(result["log_file_pattern"], [1, 14073])
                self.assertEqual(result["formatter_lookup_repeated"], [4, 33093])
                self.assertIs(result["formatter_repeat_hit"], False)
                self.assertEqual(result["map_second_bucket_index"], 4)
                self.assertEqual(result["map_size"], 2)
                self.assertEqual(result["log_file_stored"], [1, 961])
                self.assertEqual(result["log_clock_invoked"], [1, 1235])
                self.assertEqual(result["log_format_requested"], [1, 12854])
                self.assertEqual(result["pattern_literal_class"], [4, 6157])
                self.assertEqual(result["time_zone_id"], "GMT")
                self.assertEqual(result["time_zone_fallback"], 0)
                self.assertEqual(result["application_clock"], [1, 345])
                self.assertEqual(result["application_elapsed_realtime_ms"], 4_294_967_298)
                self.assertEqual(result["application_time_field"], 791)
                self.assertEqual(result["settings_initializer_bytes"], 1116 if arm else 850)
                self.assertEqual(result["settings_stores"], 12)
                self.assertEqual(result["settings_context_reads"], 2)
                self.assertEqual(result["calls"], 4575)
                self.assertEqual(result["steps"], 7582)
                self.assertEqual(result["provider_code_bytes"], 53676 if arm else 39120)
                self.assertTrue(result["provider_invoked"])
                self.assertTrue(result["provider_attached"])
                self.assertFalse(result["provider_published"])
                self.assertEqual(result["initialized_providers"], 4)
                self.assertEqual(result["pending_providers"], 0)
                self.assertTrue(result["provider_on_create"])
                self.assertTrue(result["provider_super_bound"])
                self.assertEqual(result["provider_methods_compiled"], 134)
                self.assertIsNone(result["pending_provider_method"])
                self.assertEqual(result["returned_provider_method"], [3, 24726])
                self.assertTrue(result["next_provider_constructed"])
                self.assertEqual(result["next_provider_static_target"], [1, 12747])
                self.assertEqual(result["initialized_arrays"], [[1, 2449, 4], [4, 7258, 4]])
                self.assertEqual(result["indexed_constructor"], [4, 21178, 0])
                self.assertIsNone(result["pending_static_target"])
                self.assertEqual(result["indexed_instances"], 4)
                self.assertEqual(result["indexed_hits"], 4)
                self.assertEqual(result["configuration_constructor"], [1, 12741])
                self.assertEqual(result["checked_accounts"], 4)
                self.assertEqual(result["active_accounts"], 0)
                self.assertIs(result["next_provider_on_create"], True)
                self.assertEqual(result["simple_provider_methods"], [[4, 33787, 33791]])
                self.assertEqual(result["simple_provider_results"], [True])
                self.assertTrue(result["initializer_context_bound"])
                self.assertEqual(result["initializer_factory"], [3, 24717])
                self.assertEqual(result["initializer_marker"], "0x7f0f2349")
                self.assertEqual(result["discovered_initializers"], [[3, 2662], [3, 2994]])
                self.assertEqual(result["selected_initializer"], [3, 2662])
                self.assertEqual(result["trace_linkage_error"], "NoSuchMethodError")
                self.assertEqual(result["trace_catch_op"], 8)
                self.assertEqual(result["trace_app_tag"], 4096)
                self.assertEqual(result["nested_trace_section"], "EmojiCompatInitializer")
                self.assertEqual(result["initializer_constructor"], [3, 18881])
                self.assertEqual(result["initializer_dependencies"], [3, 18885])
                self.assertEqual(result["initializer_dependency"], [3, 2994])
                self.assertEqual(result["dependency_constructor"], [3, 21508])
                self.assertEqual(result["dependency_bridge"], [3, 21510])
                self.assertEqual(result["typed_initializer"], [3, 21509])
                self.assertEqual(result["eager_membership"], [3, 24719])
                self.assertEqual(result["lifecycle_dispatcher"], [3, 21413])
                self.assertEqual(result["lifecycle_listener"], [3, 2972])
                self.assertEqual(result["lifecycle_callbacks"], 7)
                self.assertEqual(result["lifecycle_events_delivered"], 0)
                self.assertEqual(result["lifecycle_owner_clinit"], [3, 21526])
                self.assertEqual(result["lifecycle_owner_static"], [3, 11035])
                self.assertEqual(result["lifecycle_owner_object_count"], 15)
                self.assertEqual(result["lifecycle_enum_size"], 5)
                self.assertEqual(result["owner_attachment"], [3, 21532])
                self.assertEqual(result["owner_handler_field"], [3, 11028])
                self.assertEqual(result["owner_event_field"], [1, 116])
                self.assertEqual(result["owner_event"], "ON_CREATE")
                self.assertEqual(result["lifecycle_event_method"], [3, 21428])
                self.assertEqual(result["main_thread_guard"], [3, 21424])
                self.assertEqual(result["task_executor_clinit"], [3, 10266])
                self.assertEqual(result["task_executor_factory"], [3, 10271])
                self.assertEqual(result["worker_factory"], [3, 1318])
                self.assertEqual(result["thread_pool_size"], 4)
                self.assertEqual(result["thread_predicate"], [3, 10273])
                self.assertEqual(result["thread_delegate"], [3, 10281])
                self.assertEqual(result["lifecycle_enum_maps"], [3, 21388])
                self.assertEqual(result["lifecycle_target_getter"], [1, 741])
                self.assertEqual(result["lifecycle_target_state"], "CREATED")
                self.assertEqual(result["lifecycle_move"], [3, 21432])
                self.assertEqual(result["lifecycle_state_field"], 10990)
                self.assertEqual(result["lifecycle_sync"], [3, 21437])
                self.assertEqual(result["lifecycle_observer_size"], [3, 10339])
                self.assertEqual(result["lifecycle_observers"], 0)
                self.assertEqual(result["lifecycle_owner_listener"], [3, 2998])
                self.assertEqual(result["lifecycle_owner_callback_field"], 11025)
                self.assertEqual(result["lifecycle_accessor"], [3, 21535])
                self.assertEqual(result["cached_initializer"], [3, 2994])
                self.assertEqual(result["closed_trace"], [3, 24747])
                self.assertEqual(result["trace_end_service"], 2318)
                self.assertEqual(result["returned_initializer"], [3, 24716])
                self.assertEqual(result["resumed_bridge"], [3, 18883])
                self.assertEqual(result["typed_config_factory"], [3, 18882])
                self.assertEqual(result["configuration_loader"], [3, 18875])
                self.assertEqual(result["loader_context_field"], 9247)
                self.assertEqual(result["configuration_base"], [3, 18804])
                self.assertEqual(result["glyph_checker"], [3, 18781])
                self.assertEqual(result["glyph_size_bits"], 0x41200000)
                self.assertEqual(result["configuration_strategy"], 1)
                self.assertEqual(result["emoji_factory"], [3, 18843])
                self.assertEqual(result["emoji_instance_lock"], 9213)
                self.assertEqual(result["emoji_configuration_lock"], 9206)
                self.assertEqual(result["emoji_instance_field"], 9238)
                self.assertIs(result["emoji_published"], True)
                self.assertEqual(result["emoji_constructor"], [3, 18830])
                self.assertEqual(result["emoji_load_state"], 3)
                self.assertEqual(result["emoji_copied_fields"], 8)
                self.assertEqual(result["emoji_main_handler"], 2)
                self.assertEqual(result["emoji_array_initializer"], [3, 10779])
                self.assertEqual(result["emoji_array_constructor"], [3, 10780])
                self.assertEqual(result["emoji_sized_constructor"], [3, 10781])
                self.assertEqual(result["emoji_callback_count"], 0)
                self.assertEqual(result["emoji_helper_constructor"], [3, 18787])
                self.assertEqual(result["emoji_helper_parent"], [3, 18796])
                self.assertEqual(result["emoji_load_method"], [3, 18848])
                self.assertEqual(result["emoji_get_state"], [3, 18836])
                self.assertEqual(result["emoji_delay"], [3, 18884])
                self.assertEqual(result["cached_component"], [3, 24718])
                self.assertEqual(result["cached_query"], [3, 24715])
                self.assertEqual(result["lifecycle_owner_type"], [3, 2976])
                self.assertEqual(result["lifecycle_registry_get"], [3, 21536])
                self.assertEqual(result["lifecycle_observer_constructor"], [3, 18861])
                self.assertEqual(result["lifecycle_observer_capture_fields"], [9239, 9240])
                self.assertEqual(result["lifecycle_add_observer"], [3, 21420])
                self.assertEqual(result["observer_wrapper_type"], [3, 2977])
                self.assertEqual(result["observer_state_constructor"], [3, 21416])
                self.assertEqual(result["observer_cache_init"], [3, 21442])
                self.assertEqual(result["observer_adapter_factory"], [3, 21450])
                self.assertEqual(result["observer_adapter_constructor"], [3, 21374])
                self.assertEqual(result["observer_map_append"], [3, 10297])
                self.assertEqual(result["observer_map_lookup"], [3, 10293])
                self.assertEqual(result["observer_inherited_insertion"], [3, 10336])
                self.assertEqual(result["observer_entry_constructor"], [3, 10306])
                self.assertEqual(result["observer_target_state"], [3, 21422])
                self.assertEqual(result["observer_previous"], [3, 10289])
                self.assertEqual(result["observer_contains"], [3, 10290])
                self.assertEqual(result["observer_minimum"], [3, 21431])
                self.assertEqual(result["observer_push_parent"], [3, 21434])
                self.assertEqual(result["observer_up_reference"], [3, 21393])
                self.assertEqual(result["observer_up_method"], [1, 743])
                self.assertEqual(result["observer_up_event"], [1, 116])
                self.assertEqual(result["observer_dispatch"], [3, 21417])
                self.assertEqual(result["observer_callback_interface"], [3, 21414])
                self.assertEqual(result["observer_callback"], [3, 21375])
                self.assertEqual(result["observer_switch_init"], [3, 21373])
                self.assertEqual(result["listener_interface"], [3, 21367])
                self.assertEqual(result["observer_listener"], [3, 18862])
                self.assertEqual(result["listener_default"], [3, 21347])
                self.assertEqual(result["observer_pop"], [3, 21433])
                self.assertEqual(result["observer_endpoints"], [[3, 10329], [3, 10335]])
                self.assertEqual(result["observer_entry_get"], [3, 10309])
                self.assertIsNone(result["pending_initializer_method"])
                self.assertEqual(result["boxed_initializer_method"], [3, 63365])
                self.assertEqual(result["initializer_cache_get"], [3, 64561])
                self.assertEqual(result["initializer_cache_hits"], 1)
                self.assertEqual(result["initializer_cache_size"], 2)
                self.assertEqual(result["provider_metadata_entries"], 2)
                self.assertIsNone(result["pending_trace_section"])
                self.assertEqual(result["startup_ended_step"], 2384)
                self.assertEqual(result["application_callback"], [1, 9446])
                self.assertEqual(result["application_callback_units"], 273)
                self.assertEqual(result["application_callback_handlers"], 4)
                self.assertEqual(result["application_loader_import"], [1, 12133])
                self.assertEqual(result["application_native_import"], [1, 13016])
                self.assertTrue(result["provider_path_built"])
                self.assertEqual(result["provider_xml_events"], 12)
                self.assertEqual(result["provider_paths_added"], 4)
                self.assertTrue(result["provider_xml_returned"])
                self.assertEqual(result["provider_resolved_resource"], "0x7f120007")
                self.assertIs(result["provider_cache_hit"], False)
                self.assertFalse(result["application_on_create"])
                self.assertEqual(result["uri_grants"], 0)
                with self.assertRaises(RuntimeError):
                    probe["validate"](text, arm, level)
                for a, b in [
                    ("calls=4575", "calls=673"), ("steps=7582", "steps=968"),
                    ("next=4/5487", "next=4/6279"), ("fields=3 uid=1000", "fields=2 uid=1000"),
                    ("inherited_attach=true", "inherited_attach=false"), ("init=29653", "init=29661"),
                    ("onCreate=29661", "onCreate=12757"), ("invoking=4/31331", "invoking=1/31331"),
                    ("target=1/12747", "target=4/12747"), ("getActivatedAccountsCount", "getInstance"),
                    ("class=1/3111", "class=4/3111"), ("clinit=12740", "clinit=21177"),
                    ("field=2449 slots=4", "field=7258 slots=4"), ("integers=9", "integers=8"),
                    ("count=12747", "count=21186"), ("invoking=1/9027", "invoking=4/9027"),
                    ("index=3 target=4/21186", "index=1 target=4/21186"),
                    ("class=4/3617", "class=1/3617"), ("clinit=21177", "clinit=12740"),
                    ("field=7258 slots=4", "field=7258 slots=0"), ("invoking=4/21186", "waiting=4/21186"),
                    ("factory=21186", "factory=21178"), ("constructor=21178", "constructor=12741"),
                    ("field=7259 objects=4 hits=4 monitor_held=false", "field=7259 objects=4 hits=4 monitor_held=true"),
                    ("invoking=1/9039", "invoking=4/9039"), ("target=4/21198", "target=1/21198"),
                    ("getUserConfig", "getInstance"), ("invoking=4/31335", "waiting=4/31335"),
                    ("target=1/12755", "target=4/12755"),
                    ("factory=12755", "factory=21186"), ("constructor=12741", "constructor=21178"),
                    ("objects=4 hits=4", "objects=4 hits=3"), ("base=9472", "base=9473"),
                    ("fields=51", "fields=49"), ("index=793 instance=794", "index=794 instance=793"),
                    ("predicate=12766", "predicate=12755"), ("lock=2502", "lock=2460"),
                    ("checked=4 active=0", "checked=3 active=0"), ("active=0", "active=1"),
                    ("onCreate=29661 returned=true", "onCreate=29661 returned=false"),
                    ("initialized provider=4/5487", "pending provider=4/5487"),
                    ("initialized provider=4/6279", "pending provider=4/6279"),
                    ("initialized provider=3/3384", "pending provider=3/3384"),
                    ("metadata_owner=3/3384", "metadata_owner=4/3384"),
                    ("init=24721", "init=33787"), ("onCreate=24726", "onCreate=29661"),
                    ("metadata=2 inherited_attach=true", "metadata=0 inherited_attach=true"),
                    ("getContext=24723", "getContext=590"), ("getApplicationContext=590", "getApplicationContext=24723"),
                    ("factory=24717", "factory=24713"), ("lock=12876", "lock=12875"),
                    ("instance=12875 monitor_held=false", "instance=12875 monitor_held=true"),
                    ("context=12872", "context=12873"), ("set=12873 map=12874", "set=12874 map=12873"),
                    ("returned=3/24713", "invoking=3/24713"),
                    ("trace=24744", "trace=24747"), ("bridge=24754", "bridge=24755"),
                    (f"sdk={level} bridge=", "sdk=0 bridge="),
                    ("section=Startup", "section=other"), ("started_step=975", "started_step=974"),
                    ("end=24747", "end_pending=24747"),
                    ("lookup=24713", "lookup=24714"), ("getProviderInfo=758", "getProviderInfo=757"),
                    ("flags=128", "flags=0"), ("field=56 entries=2", "field=56 entries=1"),
                    ("returned=3/24714", "invoking=3/24714"),
                    ("bundle=24714 calls=62", "bundle=24714 calls=53"), ("steps=84 string=", "steps=68 string="),
                    ("string=0x7f0f2349", "string=0x7f0f2348"), ("key=androidx_startup", "key=androidx_other"),
                    ("value=androidx.startup", "value=androidx.other"), ("keys=2 classes=2", "keys=1 classes=2"),
                    ("discovered=2", "discovered=1"), ("interface=Landroidx/startup/", "interface=Ljava/lang/"),
                    ("forName=3/2662", "forName=4/2662"), ("forName=3/2994", "forName=3/2662"),
                    ("constants=2", "constants=0"), ("assignable=true", "assignable=false"),
                    ("selected=true", "selected=false"), ("initializer=3/2662", "initializer=3/2994"),
                    ("visiting=0", "visiting=1"), ("visiting=0 returned=3/24716", "visiting=0 invoking=3/24716"),
                    ("recursive=24716", "recursive=24714"), ("invoking=3/24749", "invoking=3/24744"),
                    ("cache_field=12883", "cache_field=0"), ("trace_missing=2319", "trace_missing=2318"),
                    ("NoSuchMethodError", "NoClassDefFoundError"), ("caught_op=8", "caught_op=6"),
                    ("invoking=3/24750", "returned=3/24750"),
                    ("reflection=24750", "reflection=24749"), ("calls=59 steps=77", "calls=44 steps=56"),
                    ("tag_field=12885", "tag_field=12883"), ("tag=4096", "tag=0"),
                    ("invoke=63871", "invoke=63872"), ("enabled=true", "enabled=false"),
                    ("section=EmojiCompatInitializer", "section=other"), ("started_step=1114", "started_step=1115"),
                    ("nested=true", "nested=false"), ("getDeclaredConstructor=63413", "getDeclaredConstructor=63412"),
                    ("newInstance=63832", "newInstance=63833"), ("visiting=1", "visiting=0"),
                    ("constructor=3/18881", "constructor=3/21508"),
                    ("base=63621", "base=0"), ("published=true", "published=false"),
                    ("interface=24730", "interface=24729"), ("dependencies=3/18885", "dependencies=3/21511"),
                    ("collection=64361 size=1", "collection=64350 size=0"),
                    ("dependency=3/2994", "dependency=3/2662"), ("visiting=2", "visiting=1"),
                    ("started_step=1196", "started_step=1195"),
                    ("constructor=3/21508", "constructor=3/18881"),
                    ("dependencies=3/21511", "dependencies=3/18885"),
                    ("collection=64350 size=0", "collection=64361 size=1"),
                    ("bridge=3/21510", "bridge=3/18883"), ("returned=3/21509", "invoking=3/21509"),
                    ("reused=24717", "reused=24718"), ("getClass=63624", "getClass=63625"),
                    ("membership=24719", "membership=24717"), ("discovered=true", "discovered=false"),
                    ("dispatcher=3/21413", "dispatcher=3/21411"), ("LifecycleDispatcher;", "LifecycleRegistry;"),
                    ("clinit=21411", "clinit=21412"), ("field=10980", "field=0"),
                    ("getAndSet=64905", "getAndSet=64902"), ("previous=false", "previous=true"),
                    ("listener=3/2972", "listener=3/2957"), ("constructor=21407", "constructor=21359"),
                    ("parent=21359", "parent=21407"), ("register=180", "register=181"),
                    ("callbacks=7", "callbacks=6"), ("delivered=0", "delivered=1"),
                    ("singleton=3/2999", "singleton=1/2999"), ("clinit=21526", "clinit=21527"),
                    ("methods=11 calls=98 steps=109", "methods=11 calls=98 steps=108"),
                    ("objects=21 fields=32", "objects=20 fields=32"),
                    ("objects=21 fields=32", "objects=21 fields=28"),
                    ("defaults=1 enum=5", "defaults=0 enum=4"), ("field=11035", "field=11026"),
                    ("owner_init=3/21537", "owner_init=3/21526"), ("attach=21532", "attach=21537"),
                    ("handler=11028", "handler=11031"), ("registry=11031", "registry=11028"),
                    ("enum_ref=3/10967", "enum_ref=1/10967"), ("class=1/417 field=116", "class=3/417 field=116"),
                    ("clinit=737", "clinit=738"), ("constructor=738", "constructor=737"),
                    ("count=7 name=ON_CREATE ordinal=0", "count=7 name=ON_START ordinal=1"),
                    ("event=3/21428", "event=3/21432"), ("handleLifecycleEvent", "moveToState"),
                    ("guard=21424", "guard=21428"), ("field=10984 enabled=true", "field=10984 enabled=false"),
                    ("executors=3/1317", "executors=3/1319"), ("clinit=10266", "clinit=10267"),
                    ("fields=3838,3836", "fields=3836,3838"), ("predicate=10273", "predicate=10286"),
                    ("task_factory=3/10271", "task_factory=3/10273"), ("volatile=3837", "volatile=3836"),
                    ("released=true", "released=false"), ("constructors=4 calls=26", "constructors=3 calls=24"),
                    ("fixed_pool=64837", "fixed_pool=64836"), ("limit=4 workers=0", "limit=4 workers=4"),
                    ("queued=0 factory=1318", "queued=1 factory=1318"), ("newThread=10277", "newThread=10276"),
                    ("stem=3839 counter=0", "stem=3840 counter=1"), ("thread_check=3/10273", "thread_check=3/10286"),
                    ("delegate=3835", "delegate=3834"), ("declaration=10286", "declaration=10281"),
                    ("implementation=10281", "implementation=10286"), ("steps=20 main=true", "steps=20 main=false"),
                    ("switch=3/21388", "switch=1/21388"), ("events=7 values=1/746", "events=6 values=3/746"),
                    ("states=5 values=3/21402", "states=6 values=1/21402"),
                    ("target_ref=3/21391 method=1/741", "target_ref=1/741 method=3/21391"),
                    ("key=1 field=10974", "key=2 field=10975"), ("state=CREATED", "state=STARTED"),
                    ("move=3/21432 calls=12 steps=21", "move=3/21432 calls=9 steps=16"),
                    ("state_field=10990", "state_field=10989"), ("handling=10985", "handling=10987"),
                    ("counter=10983", "counter=10984"), ("sync=3/21437", "sync_pending=21437"),
                    ("weak=10986", "weak=10987"), ("check=21429", "check=21432"),
                    ("size=10299 inherited=10339", "size=10339 inherited=10299"),
                    ("observers=0", "observers=1"), ("owner_listener=3/2998", "owner_listener=3/2972"),
                    ("constructor=21521", "constructor=21407"), ("captured=11025", "captured=11026"),
                    ("calls=4 steps=4 register=180", "calls=2 steps=2 register=180"),
                    ("accessor=3/21535", "accessor=3/21537"), ("singleton=11035", "singleton=11025"),
                    ("owner_type=2999", "owner_type=2994"), ("initializer=2994", "initializer=2999"),
                    ("remove=64666", "remove=64657"), ("put=64565", "put=64557"),
                    ("visiting=0 put=", "visiting=1 put="), ("cached=2", "cached=1"),
                    ("bridge=3/21510 calls=3 steps=3", "bridge=3/21510 calls=1 steps=1"),
                    ("end=3/24747", "end=3/24744"), ("service=2318", "service=2316"),
                    ("ended_step=1701", "ended_step=1696"), ("returned=3/24716", "invoking=3/24716"),
                    ("bridge=3/18883", "bridge=3/21510"), ("returned=3/18882", "invoking=3/18882"),
                    ("deferred=3/18882", "deferred=3/18883"), ("config=2657", "config=2660"),
                    ("constructor=18868", "constructor=18804"), ("loader=3/2660", "loader=3/2657"),
                    ("constructor=18875", "constructor=18868"), ("field=9247", "field=9240"),
                    ("configuration_base=3/18804", "configuration_base=3/18868"), ("checker=2641", "checker=2660"),
                    ("loader_field=9200", "loader_field=9197"), ("glyph_clinit=3/18780", "glyph_clinit=3/18781"),
                    ("thread_local=9188", "thread_local=9186"), ("paint=9187", "paint=9188"),
                    ("size_bits=0x41200000", "size_bits=0x0000000a"), ("require=3/15374", "require=3/15373"),
                    ("reference=18869", "reference=18810"), ("setter=18810", "setter=18869"),
                    ("strategy=9199 value=1", "strategy=9199 value=0"),
                    ("static_factory=3/2655", "static_factory=3/2657"), ("clinit=18829", "clinit=18830"),
                    ("locks=9213,9206", "locks=9213,9213"), ("invoke=18843", "invoke=18829"),
                    ("volatile=9238", "volatile=9237"), ("monitor_released=true", "monitor_released=false"),
                    ("monitor_released=true published=true", "monitor_released=true published=false"),
                    ("instance=3/18830", "instance=3/18829"), ("lock=9230", "lock=9213"),
                    ("state=9231 value=3", "state=9231 value=0"), ("copied=8", "copied=7"),
                    ("handler=9232", "handler=9231"), ("queue=2", "queue=1"),
                    ("collection=3/1416", "collection=3/1419"), ("clinit=10779", "clinit=10780"),
                    ("arrays=5701,5702", "arrays=5701,5701"), ("ctor=10780", "ctor=10781"),
                    ("sized=10781", "sized=10780"), ("size=0 callbacks=9229", "size=1 callbacks=9229"),
                    ("compat=3/2644", "compat=3/2645"), ("ctor=18787", "ctor=18796"),
                    ("parent=18796", "parent=18787"), ("backref=9193", "backref=9191"),
                    ("helper=9228", "helper=9227"), ("metadata=3/18848", "metadata=3/18836"),
                    ("strategy=1 getter=18836", "strategy=0 getter=18836"),
                    ("state=3 released=true", "state=3 released=false"),
                    ("defer_resume=3/18884", "defer_resume=3/18882"),
                    ("factory=24717 calls=16", "factory=24717 calls=13"),
                    ("component=24718", "component=24715"), ("query=24715", "query=24718"),
                    ("map_get=64561", "map_get=64560"), ("dependency=1 interface=2976", "dependency=0 interface=2976"),
                    ("interface=2976", "interface=2975"), ("registry_get=3/21415", "registry_get=3/21536"),
                    ("target=21536", "target=21535"), ("field=11031 listener=2656", "field=11028 listener=2656"),
                    ("ctor=18861", "ctor=18862"), ("captures=9239,9240", "captures=9240,9239"),
                    ("add=21404", "add=21420"), ("registry_add=3/21420", "registry_add=3/21404"),
                    ("guard=21424 calls=12", "guard=21424 calls=6"),
                    ("task_factory=3/10271 calls=13", "task_factory=3/10271 calls=10"),
                    ("thread_check=3/10273 calls=8", "thread_check=3/10273 calls=4"),
                    ("implementation=10281 calls=14", "implementation=10281 calls=7"),
                    ("label=35504", "label=35505"), ("destroyed=false", "destroyed=true"),
                    ("observer_state=2977", "observer_state=2976"),
                    ("observer_wrapper=3/21416", "observer_wrapper=3/21417"), ("clinit=21442", "clinit=21443"),
                    ("caches=10994,10995", "caches=10995,10994"), ("factory=21450", "factory=21448"),
                    ("event=2974 full=2958", "event=2958 full=2974"),
                    ("observer_adapter=3/2960", "observer_adapter=3/2974"), ("ctor=21374", "ctor=21375"),
                    ("captures=10959,10960", "captures=10960,10959"), ("fields=10981,10982", "fields=10982,10981"),
                    ("observer_map=3/10297", "observer_map=3/10296"), ("lookup=10293", "lookup=10294"),
                    ("table=3845", "table=3844"), ("hash_get=64446", "hash_get=64450"),
                    ("hash_put=64450", "hash_put=64446"), ("observer_insert=3/10296", "observer_insert=3/10297"),
                    ("inherited=10336", "inherited=10337"), ("entry=1324", "entry=1323"), ("ctor=10306", "ctor=10305"),
                    ("fields=3846,3849", "fields=3849,3846"), ("links=3858,3855 count=1", "links=3855,3858 count=1"),
                    ("links=3858,3855 count=1", "links=3858,3855 count=0"),
                    ("observer_target=3/21422", "observer_target=3/21421"), ("parents=10989", "parents=10990"),
                    ("is_empty=64216", "is_empty=64217"), ("min=21431", "min=21432"),
                    ("observer_previous=3/10289", "observer_previous=3/10290"), ("field=3848", "field=3847"),
                    ("contains=10290", "contains=10289"), ("hash_contains=64443", "hash_contains=64446"),
                    ("compare=21398", "compare=21399"), ("difference=-1", "difference=0"),
                    ("observer_push=3/21434", "observer_push=3/21433"), ("add=64207", "add=64208"),
                    ("up_ref=3/21393", "up_ref=1/743"), ("target=1/743", "target=3/21393"),
                    ("selector=113", "selector=112"), ("ordinal=747", "ordinal=746"),
                    ("key=5 event=116", "key=4 event=116"), ("key=5 event=116", "key=5 event=117"),
                    ("observer_dispatch=3/21417", "observer_dispatch=3/21416"),
                    ("selector=1/741", "selector=3/21391"), ("difference=1 interface=21414", "difference=-1 interface=21414"),
                    ("interface=21414", "interface=21415"), ("min=21431 calls=7 steps=18", "min=21431 calls=2 steps=6"),
                    ("observer_callback=3/21375", "observer_callback=3/21374"),
                    ("values=1/746 calls=10", "values=1/746 calls=5"),
                    ("table=2959 clinit=21373", "table=2960 clinit=21388"),
                    ("field=10958 key=1", "field=10958 key=7"), ("interface=21367", "interface=21371"),
                    ("observer_listener=3/18862", "observer_listener=3/18864"),
                    ("companion=2955 method=21347", "companion=2956 method=21353"),
                    ("field=10982 ordinal=2", "field=10982 ordinal=1"),
                    ("observer_pop=3/21433", "observer_pop=3/21434"),
                    ("size=64224 remove=64219", "size=64224 remove=64213"),
                    ("parent=1 compare=21398", "parent=2 compare=21398"),
                    ("compare=21398 difference=0", "compare=21398 difference=-1"),
                    ("observer_sync=3/21437 observers=1", "observer_sync=3/21437 observers=0"),
                    ("eldest=10292 inherited=10329", "eldest=10292 inherited=10335"),
                    ("newest=10295 inherited=10335", "newest=10295 inherited=10329"),
                    ("get_value=64553 target=10309", "get_value=64553 target=10308"),
                    ("registry_add=3/21420 calls=43", "registry_add=3/21420 calls=40"),
                    ("boxed=3/63365", "waiting=3/63365"),
                    ("returned=3/24726 result=true", "returned=3/24726 result=false"),
                    ("cache_get=64561", "cache_get=64565"), ("hits=1 cached=2", "hits=0 cached=2"),
                    ("Application linked=1/9446", "Application returned=1/9446"),
                    ("units=273 ops=126", "units=13 ops=7"), ("handlers=4 imports=28", "handlers=3 imports=28"),
                    ("literals=8 loader=12133", "literals=8 loader=12130"),
                    ("native=13016", "native=13009"), ("completed=false", "completed=true"),
                    ("field=774 applicationLoaderInstance=Application", "field=774 applicationLoaderInstance=Null"),
                    ("field=771 applicationContext=Application", "field=771 applicationContext=Null"),
                    ("entered=344 completed=338", "entered=344 completed=14"),
                    ("Application entered=1/9446", "Application entered=1/9447"),
                    ("calls=17 steps=20 completed=false", "calls=6 steps=8 completed=false"),
                    ("getter=9425 super=41", "getter=9424 super=41"),
                    ("field=802 unit=13", "field=802 unit=14"),
                    ("initialized=1/9492", "waiting=1/9493"),
                    ("settings returned=1/9492", "settings entered=1/9492"),
                    ("calls=22 steps=32 stores=12", "calls=22 steps=31 stores=12"),
                    ("stores=12 cells=11", "stores=12 cells=12"),
                    ("context=771 reads=2", "context=772 reads=1"),
                    ("mode=0 opened=1/105", "mode=1 opened=1/105"),
                    ("opened=1/105", "opened=1/148"),
                    ("boolean=1/148 queries=0", "boolean=1/148 queries=1"),
                    ("Application resumed=1/9446", "Application returned=1/9446"),
                    ("builder=923 ctor=1203 append=1215", "builder=924 ctor=1203 append=1215"),
                    ("unit=28 clock=1/345", "unit=28 waiting=1/105"),
                    ("elapsedRealtime()J", "elapsedRealtime()I"),
                    ("startTime=Long(4294967298)", "startTime=Long(2)"),
                    ("clock_ms=4294967298", "clock_ms=4294967297"),
                    ("append_long=1211", "append_long=1215"),
                    ("invoke=1/9902", "invoke=1/9910"),
                    ("unit=41 initializing=1/9897", "unit=41 waiting=1/9902"),
                    ("logger returned=1/9897", "logger entered=1/9897"),
                    ("units=7 ops=5", "units=7 ops=4"),
                    ("literals=2 writes=2", "literals=2 writes=1"),
                    ("flag=957 instance=955", "flag=955 instance=957"),
                    ("instance=955 target=1/9902", "instance=955 waiting=1/9897"),
                    ("message entered=1/9902", "message returned=1/9902"),
                    ("delegate=1/9910 calls=3 steps=4", "delegate=1/9910 calls=2 steps=3"),
                    ("task=4/23110", "task=1/9889"), ("post=4/22336", "post=1/9757"),
                    ("post=4/22336 target=1/9913", "post=4/22336 target=1/9902"),
                    ("singleton entered=1/9913", "singleton returned=1/9913"),
                    ("field=955 reads=2", "field=955 reads=1"),
                    ("ctor=1/9898 base=1125", "ctor=1/9898 base=9898"),
                    ("stores=9 flag=802", "stores=8 flag=802"),
                    ("calls=18 steps=23 target=1/9916", "calls=18 steps=23 waiting=1/9913"),
                    ("log_init entered=1/9916", "log_init returned=1/9916"),
                    ("flag=964 ready=false", "flag=964 ready=true"),
                    ("locale=221 pattern=14074", "locale=220 pattern=14073"),
                    ("waiting=1/12854", "waiting=1/12856"),
                    ("factory=4/32927", "factory=1/32927"),
                    ("format=4/32910", "format=4/32927"),
                    ("queue=4/22324", "queue=4/22336"),
                    ("format_init entered=4/32905", "format_init returned=4/32905"),
                    ("fields=6 request=6145", "fields=5 request=6145"),
                    ("parent=4/33086", "parent=4/33087"),
                    ("fields=2 request=969", "fields=2 request=369"),
                    ("target=2/4126", "target=4/4126"),
                    ("map_init entered=2/4126", "map_init returned=2/4126"),
                    ("runtime=9360", "runtime=9359"),
                    ("processors=9359", "processors=9360"),
                    ("field=951", "field=955"),
                    ("ints=5 array=967", "ints=4 array=968"),
                    ("records=3 calls=70", "records=2 calls=70"),
                    ("map_layout returned=2/4126", "map_layout entered=2/4126"),
                    ("fields=[969, 971", "fields=[971, 969"),
                    ("offsets=56,72,8,16,8", "offsets=56,72,0,16,8"),
                    ("base=8 scale=8", "base=0 scale=8"),
                    ("leading=28 shift=3", "leading=28 shift=4"),
                    ("allocated=2/369", "allocated=4/969"),
                    ("slots=10 capacity=7", "slots=10 capacity=0"),
                    ("returned=2/4128", "waiting=2/4128"),
                    ("base=9518 field=969", "base=9518 field=971"),
                    ("offset=56 value=16", "offset=72 value=16"),
                    ("table_size returned=2/4181", "table_size entered=2/4181"),
                    ("input=11 result=16", "input=7 result=8"),
                    ("cache_class returned=4/33086", "cache_class entered=4/33086"),
                    ("field=43014 next_allocation=4/6145", "field=43013 next_allocation=4/6145"),
                    ("cache_object allocated=4/6145", "cache_object allocated=4/6175"),
                    ("parent=4/33087", "parent=4/33086"),
                    ("returned=4/32902", "entered=4/32902"),
                    ("member=43015 map=2/4128", "member=43014 map=2/4128"),
                    ("capacity=7 control=16", "capacity=7 control=0"),
                    ("format_class returned=4/32905", "format_class entered=4/32905"),
                    ("field=42934 next_call=4/32927", "field=42934 next_call=4/32910"),
                    ("format_call entered=4/32927", "format_call returned=4/32927"),
                    ("cache=42934 virtual=4/33093", "cache=42934 virtual=4/33088"),
                    ("pattern=14074 locale=221", "pattern=14074 locale=220"),
                    ("returned=4/6455", "waiting=4/6455"),
                    ("returned=4/6455", "returned=4/6384"),
                    ("time_zone id=GMT", "time_zone id=GMT+00:30"),
                    ("fallback=0 allocated", "fallback=180 allocated"),
                    ("allocated=4/6174", "allocated=4/6145"),
                    ("format_key returned=4/33083", "format_key entered=4/33083"),
                    ("base=5617 values=3", "base=5617 values=2"),
                    ("values=3 field=43012", "values=3 field=43011"),
                    ("cache_member=43015", "cache_member=43014"),
                    ("invoking=4/6521", "returned=4/6521"),
                    ("map_get entered=2/4152", "map_get returned=2/4152"),
                    ("table=970 index=7", "table=966 index=5"),
                    ("node=359 spread=4178", "node=369 spread=4178"),
                    ("invoking=2/9355", "returned=2/9355"),
                    ("key_hash returned=4/33085", "key_hash entered=4/33085"),
                    ("field=43011 invoke=5622", "field=43012 invoke=5617"),
                    ("-1552315004,70702,3117319", "-1552315004,3117319,70702"),
                    ("result=1249588365", "result=1879641754"),
                    ("invoking=2/4178", "returned=2/4178"),
                    ("map_miss spread=2/4178", "map_miss spread=2/4181"),
                    ("result=1249607414", "result=1249588365"),
                    ("field=970 loaded=0", "field=969 loaded=16"),
                    ("returned=2/4152 value=null", "entered=2/4152 value=null"),
                    ("invoking=4/33088", "returned=4/33088"),
                    ("bridge=4/32903 factory=32904", "bridge=4/32904 factory=32903"),
                    ("constructors=32906,32907", "constructors=32907,32906"),
                    ("date=null base=6124", "date=0 base=5617"),
                    ("requested=4/6173", "requested=4/6156"),
                    ("printer_cache returned=4/33058", "printer_cache entered=4/33058"),
                    ("field=43004 map=2/4128", "field=43014 map=2/4128"),
                    ("printer allocated=4/6173", "printer allocated=4/6156"),
                    ("fields=43007,43009,43005", "fields=43005,43009,43007"),
                    ("init=33076 invoking=4/33078", "init=33076 returned=4/33078"),
                    ("pattern entered=4/33078", "pattern returned=4/33078"),
                    ("units=630 ops=328 switch=21", "units=630 ops=328 switch=20"),
                    ("symbols=1195 ctor=6110", "symbols=1195 ctor=6158"),
                    ("list=1208 ctor=6158", "list=1208 ctor=6110"),
                    ("arrays=2,13,13,8,8,2", "arrays=2,12,13,7,8,2"),
                    ("length=23 index=22", "length=23 index=0"),
                    ("invoked=4/33079", "waiting=4/33079"),
                    ("pattern_token returned=4/33079", "pattern_token entered=4/33079"),
                    ("units=119 ops=64", "units=119 ops=63"),
                    ("calls=17 steps=37", "calls=17 steps=36"),
                    ("first=100 length=2", "first=100 length=1"),
                    ("field=5 width=2", "field=5 width=4"),
                    ("invoked=4/33081", "returned=4/33081"),
                    ("pattern_number returned=4/33081", "pattern_number entered=4/33081"),
                    ("class=6169 constructor=33040", "class=6159 constructor=33005"),
                    ("field=42996 value=5", "field=42996 value=4"),
                    ("steps=44 first=39", "steps=44 first=100"),
                    ("substring=5696 units=1", "substring=5696 units=2"),
                    ("allocated=4/6157", "allocated=4/6161"),
                    ("pattern_literal returned=4/33000", "pattern_literal entered=4/33000"),
                    ("field=42977 char=95", "field=42977 char=46"),
                    ("steps=33 first=77", "steps=33 first=100"),
                    ("read_static=4/42995", "read_static=4/42998"),
                    ("pattern_month returned=4/33035", "pattern_month entered=4/33035"),
                    ("field=42995 first_slot=2", "field=42995 first_slot=1"),
                    ("size=Some((42979, 4))", "size=Some((42979, 3))"),
                    ("field=42977 char=46", "field=42977 char=95"),
                    ("tokens=13 added=13 returned=true", "tokens=13 added=13 returned=false"),
                    ("count=13 interface=33010", "count=12 interface=33010"),
                    ("array=9424 rules=43008", "array=9425 rules=43008"),
                    ("returned=33008:4,33002:1", "returned=33043:2,33002:1"),
                    ("field=43006 maximum=24", "field=43006 maximum=23"),
                    ("init=4/33076 constructor=4/33059", "init=4/33076 constructor=4/33058"),
                    ("stored=42936 requested=4/6156", "stored=42935 requested=4/6156"),
                    ("parser entered=4/32970", "parser returned=4/32970"),
                    ("locale=1230 ctor=6381", "locale=1230 ctor=6380"),
                    ("parts=ja,JP,JP calendar=japanese", "parts=ja,JP,jp calendar=default"),
                    ("label=10989 length=96", "label=10989 length=95"),
                    ("requested=4/6659", "returned=4/6659"),
                    ("caches_field=42965 strategies=15", "caches_field=42965 strategies=14"),
                    ("parser_pattern returned=4/6659", "parser_pattern requested=4/6659"),
                    ("alternatives=23 groups=1", "alternatives=23 groups=2"),
                    ("atoms=30 stored=42968", "atoms=29 stored=42968"),
                    ("size=17 requested=4/6147", "size=16 requested=4/6147"),
                    ("parser_ctor entered=4/32972", "parser_ctor returned=4/32972"),
                    ("calendar=6229", "calendar=6235"), ("set_time=6235 year=6227", "set_time=6235 year=6228"),
                    ("century=42966", "century=42974"), ("requested=4/32991", "returned=4/32991"),
                    ("parser_init entered=4/32991", "parser_init returned=4/32991"),
                    ("matcher=6662", "matcher=6645"), ("looking_at=6645", "looking_at=6641"),
                    ("group=6641", "group=6662"), ("region=0/23", "region=1/23"),
                    ("span=0/2", "span=0/3"), ("current=42967", "current=42968"),
                    ("requested=4/32988", "returned=4/32988"),
                    ("parser_select returned=4/32988", "parser_select entered=4/32988"),
                    ("calls=2 first=42950", "calls=1 first=42950"), ("first=42950", "first=42949"),
                    ("end=6636", "end=6650"), ("region_end=6650", "region_end=6636"),
                    ("region_call=6649", "region_call=6650"), ("region=2/23", "region=0/23"),
                    ("span=2/3", "span=2/4"), ("second=42938", "second=42939"),
                    ("next=42970", "next=42967"), ("requested=4/32961", "returned=4/32961"),
                    ("parser_emit number=32955", "parser_emit number=32961"),
                    ("quote=32952", "quote=32955"), ("digit=5398", "digit=5399"),
                    ("tokens=13 literals=6", "tokens=12 literals=6"),
                    ("array=42975 size=7", "array=42975 size=13"),
                    ("units=100 requested=4/6659", "units=100 returned=4/6659"),
                    ("parser_generated returned=4/6659", "parser_generated requested=4/6659"),
                    ("groups=7 atoms=20", "groups=6 atoms=20"),
                    ("stored=42971", "stored=42968"), ("init=4/32991", "init=4/32972"),
                    ("format_return parser=4/32972", "format_return parser=4/32991"),
                    ("stored=42935", "stored=42936"),
                    ("constructors=32907,32906", "constructors=32906,32907"),
                    ("bridge=32903 requested=4/6522", "bridge=32903 requested=4/6521"),
                    ("map_insert entered=2/4165", "map_insert entered=4/4165"),
                    ("only_if_absent=true", "only_if_absent=false"),
                    ("invoking=2/4166", "returned=2/4166"),
                    ("map_written returned=2/4166", "map_written returned=4/4166"),
                    ("init=4156 read=4180", "init=4156 read=4181"),
                    ("ctor=4059 swap=4133", "ctor=4058 swap=4132"),
                    ("count=4132 capacity=16", "count=4132 capacity=15"),
                    ("threshold=12 hash=1249607414", "threshold=16 hash=1249607414"),
                    ("index=6 size=1 old=null", "index=5 size=1 old=null"),
                    ("index=6 size=1 old=null", "index=6 size=2 old=formatter"),
                    ("format_complete put=2/4165", "format_complete put=2/4166"),
                    ("factory=4/32927 result=formatter", "factory=4/32927 result=null"),
                    ("log_date stored=958", "log_date stored=961"),
                    ("next_pattern=14073", "next_pattern=14074"),
                    ("next_field=961 invoking=1/12856", "next_field=961 waiting=1/12856"),
                    ("format_repeat factory=4/32927", "format_repeat factory=4/32928"),
                    ("get=2/4152 pattern=14073", "get=2/4152 pattern=14074"),
                    ("hit=false returned=true", "hit=true returned=true"),
                    ("map_reused hash=1462546228", "map_reused hash=1249607414"),
                    ("index=4 size=2 traversed=0", "index=5 size=1 traversed=1"),
                    ("log_file_date stored=961", "log_file_date stored=958"),
                    ("clock=1/1235 wide=true", "clock=1/1235 wide=false"),
                    ("Application continuation prior=5411", "Application continuation prior=5410"),
                    ("parser_class returned=4/32970", "parser_class entered=4/32970"),
                    ("strategies=15 constructors=49", "strategies=15 constructors=48"),
                    ("bridge=32960 base=32959", "bridge=32959 base=32960"),
                    ("object=5617 member=42939", "object=5617 member=42940"),
                    ("42949:1,42961:2", "42949:2,42961:1"),
                    ("42953:11,42959:11", "42953:11,42959:10"),
                    ("tokens=13 added=13 returned=true", "tokens=2 added=2 returned=true"),
                    ("select=33081 add=6355", "select=33081 add=6356"),
                    ("printer=6173 field=42936", "printer=6173 field=42935"),
                    ("parser=6156 field=42935", "parser=6156 field=42936"),
                    ("TimeZone;->getDefault()", "Locale;->getDefault()"),
                    ("key=6174 ctor=33083", "key=6175 ctor=33087"),
                    ("create=33088 bridge=32903", "create=33088 bridge=32904"),
                    ("atomic returned=2/4233", "atomic entered=2/4233"),
                    ("initializer=2/4226", "initializer=2/4233"),
                    ("getter=2/4234", "getter=1/4234"),
                    ("member=975 destination=959", "member=959 destination=975"),
                    ("destination=959 calls=15", "destination=959 calls=14"),
                    ("getSharedPreferences(Ljava/lang/String;I)", "getSharedPreferences(Ljava/lang/String;J)"),
                    ("startup_ended_step=2384", "startup_ended_step=0"), (";->valueOf(Z)", ";->valueOf(I)"),
                    ("discoverAndInitialize()V", "onCreate()Z"),
                    ("inherited=4/6279", "inherited=3/6279"),
                    ("init=33787", "init=29653"), ("onCreate=33791", "onCreate=29661"),
                    ("call_sound_provider exported=true", "call_sound_provider exported=false"),
                    ("grantUriPermissions=false onCreate=33791", "grantUriPermissions=true onCreate=33791"),
                    ("onCreate=33791 calls=1 steps=2 returned=true", "onCreate=33791 calls=1 steps=2 returned=false"),
                    ("clinit=12742", "clinit=12743"), ("init=12743", "init=12744"),
                    ("writes=5 strings=2", "writes=4 strings=2"), ("maps=1", "maps=0"),
                    ("attachInfo=12745", "attachInfo=12746"), ("uid=1000 super_bound", "uid=1001 super_bound"),
                    ("super_bound=true", "super_bound=false"), ("onCreate=12757", "onCreate=12745"),
                    ("returned=true", "returned=false"), ("invoked=12759", "invoked=12751"),
                    ("monitor_released=true", "monitor_released=false"), ("hit=false", "hit=true"),
                    ("monitor_held=false invoked", "monitor_held=true invoked"),
                    ("parser=12759", "parser=12751"), ("init=12738", "init=12743"),
                    ("resolved=0x7f120007", "resolved=0x7f120008"), ("invoked=12750", "invoked=12759"),
                    ("getFileProviderPathsMetaData", "getFileProviderPaths"),
                    ("parser_returned=true", "parser_returned=false"), ("cached=true", "cached=false"),
                    ("roots=4 cached", "roots=3 cached"), ("strategy_field=6743", "strategy_field=6742"),
                    ("attach_returned=true", "attach_returned=false"),
                    ("initialized provider=3/1721", "pending provider=3/1721"),
                    ("/files/cache", "/cache"), ("/files/logs", "/logs"),
                    ("root=external_files", "root=cache"), ("/storage/sdcard0", "/storage/sdcard1"),
                    ("addRoot=12739", "addRoot=12746"), ("invoked=12739", "invoked=12746"),
                    ("file_returned=true", "file_returned=false"), ("addRoot", "buildPath"),
                    ("builder=12746", "builder=12739"), ("calls=20 steps=52", "calls=15 steps=39"),
                    ("buildPath", "getPathStrategy"), ("sdk_reads=17", "sdk_reads=11"),
                    ("next=958", "next=957"), ("events=12", "events=5"), ("names=5", "names=3"),
                    ("attrs=10", "attrs=6"), ("equals=15", "equals=12"), ("external=1", "external=0"),
                    ("cache=12751", "cache=12757"), ("parsePathStrategy", "getPathStrategy"),
                    ("getPathStrategy", "parsePathStrategy"), ("initialized=4 pending=0", "initialized=3 pending=1"),
                ]:
                    self.assertIn(a, text)
                    with self.subTest(a=a, b=b), self.assertRaises(RuntimeError):
                        probe["validate"](text.replace(a, b, 1), arm, level, True)

    def test_reject_omitted_duplicate_or_mixed_events(self):
        for arm in (False, True):
            original = lines(arm, 19)
            for i in range(len(original)):
                for count in (0, 2):
                    changed = original[:i] + [original[i]] * count + original[i+1:]
                    with self.subTest(arm=arm, line=i, count=count), self.assertRaises(RuntimeError):
                        probe["validate"]("\n".join(changed), arm, 19)
            for bad in ("disk error", "ARM64 panic", "flushed=false",
                        event(not arm, 8, (6561, 88, 113)),
                        "APK prologue Application.onCreate returned",
                        "APK stream Remove elapsed_ms=Some(3) result=Ok(None)"):
                with self.subTest(arm=arm, bad=bad), self.assertRaises(RuntimeError):
                    probe["validate"]("\n".join(original + [bad]), arm, 19)

    def test_must_observe_signed_context_loader_and_monitor(self):
        for arm in (False, True):
            text = "\n".join(lines(arm, 19))
            for a, b in [
                ("API=19", "API=20"), ("platform_sdk=0", "platform_sdk=19"),
                ("minSdk=19", "minSdk=18"), ("sdk_reads=3", "sdk_reads=2"),
                ("monitor_held=false", "monitor_held=true"),
                ("ApplicationInfo.sourceDir", "ApplicationInfo.dataDir"),
                ("user/0/", "user/1/"), ("BaseDexClassLoader=false", "BaseDexClassLoader=true"),
                ("property=java.vm.version present=false", "property=java.vm.version present=true"),
                ("Set(size=1)", "Set(size=0)"), ("completed=13", "completed=12"),
                ("method=777", "method=771"), ("offset=0x59660", "offset=0x59662"),
                ("provider=3/1721", "provider=4/1721"), ("providers=4", "providers=0"),
                ("authority=org.", "authority=other."), ("exported=false", "exported=true"),
                ("grantUriPermissions=true", "grantUriPermissions=false"), ("metadata=1", "metadata=0"),
                ("0x7f120007", "0x7f120008"), ("res/xml/provider_paths.xml", "res/xml/wrong.xml"),
                ("roots=4", "roots=0"), ("no URI grants", "URI granted"),
                ("clinit=12742", "clinit=12743"), ("init=12743", "init=12744"),
                ("onCreate=12757", "onCreate=12758"), ("fields=16", "fields=0"),
                ("text_defaults=11", "text_defaults=10"), ("ops=19", "ops=18"),
                ("pending attachInfo=12745", "attached"), ("no entry", "started"),
                ("calls=88", "calls=87"), ("steps=113", "steps=112"),
                ("calls=4575", "calls=88"), ("steps=7582", "steps=113"),
                ("ApplicationEntered { providers: 4, method: 9446, pending: 12854 }", "Providers { count: 4 }"),
                (probe["CERT"], "0"*64), (probe["APK"][2], "1"*64),
                ("ApplicationEntered { providers: 4, method: 9446, pending: 12854 }", "ProvidersComplete { count: 4 }"),
                ("ApplicationEntered { providers: 4, method: 9446, pending: 12854 }", "Attached"),
                ("ApplicationEntered { providers: 4, method: 9446, pending: 12854 }", "Created"),
                ("ApplicationEntered { providers: 4, method: 9446, pending: 12854 }", 'Exception { method: 779, unit: 139, message: "SDK 0" }'),
                ("guard=ok" if arm else "pid=8", "guard=no" if arm else "pid=7"),
            ]:
                self.assertIn(a, text)
                with self.subTest(arm=arm, altered=a), self.assertRaises(RuntimeError):
                    probe["validate"](text.replace(a, b, 1), arm, 19)
            for level in (0, 3, 4, 14, 18, 20, 21):
                with self.assertRaises(RuntimeError):
                    probe["validate"](text, arm, level)


if __name__ == "__main__":
    unittest.main()
