#!/usr/bin/env python3
"""Summarize a successful single-language golden test log for GitHub Actions."""

import argparse
import re
import sys


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("language", choices=("python", "javascript"))
    language = parser.parse_args().language

    # With --nocapture the test harness can prefix a line with the test name.
    summaries = [line.rstrip() for line in sys.stdin if "GOLDEN SUMMARY" in line]
    count = sum(line.count("GOLDEN SUMMARY") for line in summaries)
    if count != 1:
        sys.exit(f"Expected one GOLDEN SUMMARY for {language}, found {count}.")
    match = re.search(
        r"GOLDEN SUMMARY compared=([0-9]+) parse_failed=([0-9]+) missing_expected=([0-9]+)$",
        summaries[0],
    )
    if not match:
        sys.exit(f"Invalid GOLDEN SUMMARY for {language}. Check golden_disposition_summary.")
    parsed, failed, missing = map(int, match.groups())
    if not parsed:
        sys.exit(f"No {language} fixtures parsed with a saved digest.")

    print(f"### {language} fixture inventory\n")
    print(f"- {parsed} parsed with a saved digest")
    print(f"- {failed} failed to parse")
    print(f"- {missing} parsed without a digest\n")
    print("Only the individual golden tests check output. See `GOLDEN DISPOSITION` in the job log for filenames.")


if __name__ == "__main__":
    main()
