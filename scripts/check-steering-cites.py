#!/usr/bin/env python3
"""CI `check-steering-cites`: every §x.y cited in steering files exists in SSOT-Kiroween.md.

Exits non-zero if a cite is broken or if no steering file is found. Run from the wiregraft repo root.
"""
import glob
import os
import re
import sys


def read_text(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def main():
    ssot = read_text("SSOT-Kiroween.md")
    have = set(re.findall(r"^#{2,3} (\d+(?:\.\d+)?)[. ]", ssot, flags=re.M))
    files = sorted(glob.glob(os.path.join(".kiro", "steering", "*.md"))
                   + glob.glob(os.path.join("ops", ".kiro", "steering", "*.md")))
    if not files:
        print("no steering files found under .kiro/steering or ops/.kiro/steering")
        return 1
    bad = 0
    for path in files:
        for ref in re.findall(r"§(\d+(?:\.\d+)?)", read_text(path)):
            if ref not in have:
                print(f"{path}: §{ref} not found in SSOT")
                bad += 1
    print(f"{len(files)} steering files, cites ok" if not bad else f"{bad} broken cites")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
