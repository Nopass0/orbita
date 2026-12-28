#!/usr/bin/env python3
"""Require both a successful app test and a bounded, aggregate-only snapshot."""
import json
import sys
from pathlib import Path
FIELDS = set("""
presented matched_launch at_exit invalid early_user_translations pages read written executed
in_text in_readonly in_writable zero_pages partial_pages cross_block_pages writes_outside_data
execution_outside_text header_read entry_page_executed payload_blocks including_directory_blocks
directory_and_payload_runs unique_sector_bytes_with_table
""".split())

def require(check):
    if not check:
        raise ValueError("Incomplete or inconsistent Telegram page observation")

def check(metrics, run):
    require(set(metrics) == FIELDS | {"suite"})
    require(metrics["suite"] == "telegram-virtual-window-v1")
    require(all(type(metrics[k]) is int and metrics[k]>=0 for k in FIELDS))
    require(metrics["presented"] == metrics["matched_launch"] == metrics["entry_page_executed"] == 1)
    require(metrics["invalid"] == metrics["at_exit"] == 0)
    n = metrics["pages"]
    require(0 < n <= 67792)
    require(0 < metrics["executed"] <= n and 0 < metrics["read"] <= n and metrics["written"] <= n)
    require(n <= metrics["executed"] + metrics["read"] + metrics["written"])
    require(n == metrics["in_text"] + metrics["in_readonly"] + metrics["in_writable"])
    require(metrics["in_text"] <= 40924 and metrics["in_readonly"] <= 23428 and metrics["in_writable"] <= 3440)
    require(metrics["zero_pages"] <= 1472 and metrics["partial_pages"] <= 3 and metrics["cross_block_pages"] <= 1036)
    blocks, runs = metrics["including_directory_blocks"], metrics["directory_and_payload_runs"]
    require(0 < metrics["payload_blocks"] <= blocks <= 1037 and blocks - metrics["payload_blocks"] <= 2)
    require(1 <= runs <= blocks)
    require(metrics["unique_sector_bytes_with_table"] == (85 + 512 * blocks + runs) * 512)
    require(run["suite"] == "telegram-desktop" and run["accelerator"] == "tcg" and run["cpus"] == 1)
    require(all(run[k] is True for k in ("telegram_direct", "telegram_native", "telegram_settings_closed")))
    require(run["elf_stats"] is False and run["cold_launch"]["login_ms"] > 0)
    medium, stats = run["launch_medium"], run["guest_timings"]
    require(medium["before_menu"] == medium["before_enter"] < medium["after_read"])
    require(stats["frames"] > 0 and stats["enosys"] == stats["protocol_errors"] == 0)

if __name__ == "__main__":
    (record,) = Path(sys.argv[1]).glob("telegram-desktop-*/telegram-page-window.json")
    values = json.loads(record.read_bytes())
    check(values, json.loads(record.with_name("result.json").read_bytes()))
    print("TCG virtual window, aggregate counts only. No timing comparison.")
    print(json.dumps(values, indent=2))
