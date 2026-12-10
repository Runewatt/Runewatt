#!/usr/bin/env python3
"""Rebuild crates/runewatt-lan/data/oui.txt, the MAC address maker table, from the IEEE
registry's public MA-L listing (https://standards-oui.ieee.org/oui/oui.txt).

    python3 scripts/oui.py path/to/oui.txt

Each output line is a 24-bit prefix in hex and the maker's name with its company-form
suffix dropped (Inc., Co., Ltd., GmbH, ...), sorted by prefix.
"""
import re
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates/runewatt-lan/data/oui.txt"
SUFFIX = re.compile(
    r"[\s,.]*\b(inc|incorporated|corp|corporation|co|company|ltd|limited|llc|l\.l\.c|gmbh|ag|sa|s\.a|"
    r"srl|s\.r\.l|spa|s\.p\.a|bv|b\.v|nv|n\.v|oy|ab|as|a/s|pty|plc|kg|kk|sas|sarl|s\.a\.s|"
    r"technology|technologies|tech|electronics|international|intl|group|holdings)\b[\s,.]*$",
    re.I,
)


def short(name: str) -> str:
    name = " ".join(name.split())
    for _ in range(4):
        cut = SUFFIX.sub("", name).strip(" ,.-")
        if not cut or cut == name:
            break
        name = cut
    return name[:48]


def main() -> None:
    rows = {}
    for line in Path(sys.argv[1]).read_text(encoding="utf-8", errors="replace").splitlines():
        m = re.match(r"^([0-9A-F]{6})\s+\(base 16\)\s+(.+)$", line.strip())
        if m:
            name = short(m.group(2))
            if name and name.lower() != "private":
                rows[m.group(1)] = name
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text("".join(f"{p} {n}\n" for p, n in sorted(rows.items())), encoding="utf-8", newline="\n")
    print(f"{len(rows)} prefixes, {OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main()
