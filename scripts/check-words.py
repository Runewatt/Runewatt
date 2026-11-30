#!/usr/bin/env python3
"""Runewatt's English display text is in US English. This fails on British spellings in the
English localization files: the common dictionary (crates/runewatt-pkg/locales/common/en.json), the
web app's text (web/src/i18n/locales/en.json) and each plugin's translations/en.json.

    python3 scripts/check-words.py          # report, exit 1 if any
    python3 scripts/check-words.py --list   # the words it looks for

Only those files are checked. Code, docs and protocol names are left alone, because devices,
services and standards spell things their own way (Tuya's `colour_data`, Home Assistant's
`timer.cancelled`), and a name a device expects must be sent as it spells it. For a one-off in
an en.json file, add the text to ALLOWED below.
"""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# British spelling (a regular expression, matched as a whole word or part of an identifier) →
# the US one.
WORDS = {
    r'colour(s|ed|ing|ful|less)?': 'color',
    r'behaviour(s|al)?': 'behavior',
    r'favourite(s|d)?': 'favorite',
    r'favour(s|ed|ing|able)?': 'favor',
    r'honour(s|ed|ing)?': 'honor',
    r'neighbour(s|hood|ing)?': 'neighbor',
    r'flavour(s|ed)?': 'flavor',
    r'humour': 'humor',
    r'labour': 'labor',
    r'armour': 'armor',
    r'endeavour(s|ed)?': 'endeavor',
    r'rumour(s|ed)?': 'rumor',
    r'vapour': 'vapor',
    r'odour(s)?': 'odor',
    r'harbour(s)?': 'harbor',
    r'(re)?organis(e|es|ed|ing|ation|ations)': 'organiz…',
    r'recognis(e|es|ed|ing|able)': 'recogniz…',
    r'(un)?authoris(e|es|ed|ing|ation)': 'authoriz…',
    r'(re)?initialis(e|es|ed|ing|ation)': 'initializ…',
    r'(re|de)?normalis(e|es|ed|ing|ation)': 'normaliz…',
    r'(de)?serialis(e|es|ed|ing|ation|er)': 'serializ…',
    r'customis(e|es|ed|ing|ation|able)': 'customiz…',
    r'prioritis(e|es|ed|ing|ation)': 'prioritiz…',
    r'optimis(e|es|ed|ing|ation|ations)': 'optimiz…',
    r'summaris(e|es|ed|ing)': 'summariz…',
    r'(mini|maxi)mis(e|es|ed|ing)': '…miz…',
    r'apologis(e|es|ed|ing)': 'apologiz…',
    r'realis(e|es|ed|ing)': 'realiz…',
    r'utilis(e|es|ed|ing|ation)': 'utiliz…',
    r'categoris(e|es|ed|ing|ation)': 'categoriz…',
    r'visualis(e|es|ed|ing|ation)': 'visualiz…',
    r'synchronis(e|es|ed|ing|ation)': 'synchroniz…',
    r'sanitis(e|es|ed|ing|ation)': 'sanitiz…',
    r'standardis(e|es|ed|ing|ation)': 'standardiz…',
    r'finalis(e|es|ed|ing)': 'finaliz…',
    r'personalis(e|es|ed|ing|ation)': 'personaliz…',
    r'analys(e|es|ed|ing)': 'analyz…',
    r'paralys(e|es|ed|ing)': 'paralyz…',
    r'cancell(ed|ing)': 'cancel…',
    r'(mis)?label(led|ling)': 'label…',
    r'model(led|ling)': 'model…',
    r'travell(ed|ing|er|ers)': 'travel…',
    r'signall(ed|ing)': 'signal…',
    r'fuell(ed|ing)': 'fuel…',
    r'(centi|milli|kilo)?metres?': 'meter',
    r'litres?': 'liter',
    r'centres?(d)?': 'center',
    r'fibres?': 'fiber',
    r'theatres?': 'theater',
    r'defence(s)?': 'defense',
    r'offence(s)?': 'offense',
    r'licence(s|d)?': 'license',
    r'catalogue(s|d)?': 'catalog',
    r'dialogue(s)?': 'dialog',
    r'grey(s|ed)?': 'gray',
    r'aluminium': 'aluminum',
    r'programme(s)?': 'program',
    r'whilst': 'while',
    r'amongst': 'among',
    r'enrol(s|ment)?': 'enroll',
    r'fulfil(s|ment)?': 'fulfill',
    r'judgement(s)?': 'judgment',
    r'acknowledgement(s)?': 'acknowledgment',
    r'cheque(s)?': 'check',
    r'tyres?': 'tire',
    r'plough': 'plow',
    r'sceptic(al)?': 'skeptic',
    r'manoeuvre(s|d)?': 'maneuver',
    r'kerb': 'curb',
    r'artefact(s)?': 'artifact',
    r'specialis(e|es|ed|ing|ation)': 'specializ…',
}

# Text an en.json file may use as it is (a device's or service's own name, say).
ALLOWED: set[str] = set()

# The English localization files: locales/**/en.json and translations/en.json.
CHECKED = re.compile(r'(^|/)(locales|translations)/(.*/)?en\.json$')

PATTERN = re.compile(
    r'(?<![A-Za-z])(' + '|'.join(f'(?:{k})' for k in WORDS) + r')(?![A-Za-z])',
    re.IGNORECASE,
)
SUGGEST = [(re.compile(f'^(?:{k})$', re.IGNORECASE), v) for k, v in WORDS.items()]


def suggestion(word: str) -> str:
    return next(v for r, v in SUGGEST if r.match(word))


def files():
    out = subprocess.run(['git', 'ls-files', '-z'], cwd=ROOT, capture_output=True, check=True).stdout
    for p in out.decode().split('\0'):
        if p and CHECKED.search(p):
            yield p


def allowed(line: str, start: int, end: int) -> bool:
    for a in ALLOWED:
        i = line.find(a)
        while i != -1:
            if i <= start < i + len(a):
                return True
            i = line.find(a, i + 1)
    return False


def main() -> int:
    sys.stdout.reconfigure(encoding='utf-8')
    if '--list' in sys.argv:
        for k, v in WORDS.items():
            print(f'{k:48} → {v}')
        return 0
    found = 0
    for p in files():
        try:
            text = (ROOT / p).read_text(encoding='utf-8')
        except (UnicodeDecodeError, FileNotFoundError):
            continue
        for n, line in enumerate(text.splitlines(), 1):
            for m in PATTERN.finditer(line):
                if allowed(line, m.start(), m.end()):
                    continue
                found += 1
                print(f'{p}:{n}: "{m.group(1)}" → {suggestion(m.group(1))}')
    if found:
        print(f'\n{found} British spelling(s). Runewatt’s English display text is in US English; see scripts/check-words.py.')
        return 1
    print('No British spellings.')
    return 0


if __name__ == '__main__':
    sys.exit(main())
