#!/usr/bin/env python3
"""Compare two result folders of run.py: every test the reference passes should pass on the candidate."""
import argparse
import xml.etree.ElementTree as ET
from pathlib import Path


def passed(folder):
    names = set()
    for report in folder.glob("*.xml"):
        for case in ET.parse(report).iter("testcase"):
            if not any(case.find(x) is not None for x in ("failure", "error", "skipped")):
                names.add(f"{case.get('classname')}::{case.get('name')}")
    return names


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("-l", "--list", action="store_true", help="name the missing tests")
    args = parser.parse_args()
    reference, candidate = passed(args.reference), passed(args.candidate)
    missing = sorted(reference - candidate)
    print(f"reference {len(reference)}; both {len(reference & candidate)}; missing {len(missing)}; candidate only {len(candidate - reference)}")
    if args.list:
        print("\n".join(missing))


if __name__ == "__main__":
    main()
