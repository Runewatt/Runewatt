#!/usr/bin/env python3
"""Runewatt is written in US English. This fails on British spellings in tracked text files.

    python3 scripts/check-words.py          # report, exit 1 if any
    python3 scripts/check-words.py --list   # the words it looks for

Home Assistant's own names keep their spelling (its `timer.cancelled` event, say): add them to
ALLOWED below, where Runewatt also accepts the US spelling as an alias. For a one-off, put
`words: ok` on the line. Translations, quoted security reviews and private notes aren't checked.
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

# Home Assistant's names, kept as it spells them. Runewatt also accepts the US spelling.
ALLOWED = {
    'timer.cancelled',
    # GitHub Actions' cancelled() and wasmtime's StreamResult::Cancelled.
    'cancelled()',
    '::Cancelled',
    # Tuya's data point codes and values (`colour_data`, `work_mode: "colour"`).
    'colour_data',
    '"colour"',
    '`colour`',
}

# Not written by us in US English: translations, quoted reviews, private notes.
EXCLUDE = [
    re.compile(r'^README\.[a-z]{2}(-[A-Za-z]+)?\.md$'),
    re.compile(r'(^|/)(locales|translations)/.*(?<!/en)\.json$'),
    re.compile(r'^docs/reviews/'),
    re.compile(r'^notes/'),
    # Released WIT is frozen, comments and all.
    re.compile(r'^wit/v[0-9]'),
    re.compile(r'(^|/)(package-lock\.json|Cargo\.lock)$'),
    re.compile(r'^scripts/check-words\.py$'),
]
TEXT = re.compile(r'\.(rs|ts|vue|js|mjs|md|toml|ya?ml|json|py|sh|css|html|txt|wit|service)$|(^|/)Dockerfile[^/]*$')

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
        if p and TEXT.search(p) and not any(e.search(p) for e in EXCLUDE):
            yield p


def allowed(line: str, start: int, end: int) -> bool:
    if 'words: ok' in line:
        return True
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
        print(f'\n{found} British spelling(s). Runewatt is written in US English; see scripts/check-words.py.')
        return 1
    print('No British spellings.')
    return 0


if __name__ == '__main__':
    sys.exit(main())
