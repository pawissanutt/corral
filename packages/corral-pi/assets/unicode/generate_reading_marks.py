#!/usr/bin/env python3
"""Generate reading-marks-17.json, the pinned Unicode data Pi's reading marks match with.

Usage: python3 -I generate_reading_marks.py <CaseFolding.txt> <DerivedGeneralCategory.txt> <out.json>
Inputs: https://www.unicode.org/Public/17.0.0/ucd/CaseFolding.txt and
https://www.unicode.org/Public/17.0.0/ucd/extracted/DerivedGeneralCategory.txt (docs/contracts/reading-marks-v1).

`fold` lists default simple case folding (statuses C and S) as flat [from, to, ...] code points; `word` lists the
code point ranges of categories L*, M*, N* and Pc as flat inclusive [first, last, ...] pairs.
"""
import hashlib
import json
import sys

VERSION = "17.0.0"


def rows(path):
    with open(path, encoding="utf-8") as f:
        for line in f:
            data = line.split("#", 1)[0].strip()
            if data:
                yield [field.strip() for field in data.split(";")]


def main(folding, categories, out):
    for path in (folding, categories):
        with open(path, encoding="utf-8") as f:
            if VERSION not in f.readline():
                raise SystemExit(f"{path} is not Unicode {VERSION}")
    fold = []
    for code, status, mapping, *_ in rows(folding):
        if status in ("C", "S"):
            fold += [int(code, 16), int(mapping, 16)]
    ranges = []
    for span, category, *_ in rows(categories):
        if category[0] in "LMN" or category == "Pc":
            first, _, last = span.partition("..")
            ranges.append((int(first, 16), int(last or first, 16)))
    ranges.sort()
    word = []
    for first, last in ranges:
        if word and first == word[-1] + 1:
            word[-1] = last
        else:
            word += [first, last]
    digest = {p.rsplit("/", 1)[-1]: hashlib.sha256(open(p, "rb").read()).hexdigest() for p in (folding, categories)}
    with open(out, "w", encoding="utf-8") as f:
        json.dump({"unicode": VERSION, "sources": digest, "fold": fold, "word": word}, f, separators=(",", ":"))
        f.write("\n")


if __name__ == "__main__":
    main(*sys.argv[1:4])
