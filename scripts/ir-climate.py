#!/usr/bin/env python3
"""Builds plugins/ir/catalog/smartir-climate.txt, the IR plugin's list of air conditioners,
from a checkout of SmartIR (https://github.com/smartHomeHub/SmartIR, MIT).

    git clone https://github.com/smartHomeHub/SmartIR /tmp/smartir
    python3 scripts/ir-climate.py /tmp/smartir

Only the list is built in: one line per code file, `id|controller|manufacturer|model;model`.
The codes themselves are fetched from the same commit when an air conditioner is added
(plugins/ir/src/ac.rs), so the plugin stays small. Files for controllers the plugin can't
send through (Xiaomi and LOOKin encodings) and files that don't parse are left out.
"""
import glob
import json
import os
import subprocess
import sys

# Controller letters, read back by plugins/ir/src/ac.rs.
CONTROLLERS = {('Broadlink', 'Base64'): 'B', ('ESPHome', 'Raw'): 'E'}
OUT = os.path.join(os.path.dirname(__file__), '..', 'plugins', 'ir', 'catalog', 'smartir-climate.txt')


def clean(text):
    return ' '.join(str(text).replace('|', '/').replace(';', ',').split())


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = sys.argv[1]
    commit = subprocess.run(['git', '-C', root, 'rev-parse', 'HEAD'], capture_output=True, text=True,
                            check=True).stdout.strip()
    lines = []
    skipped = 0
    for path in glob.glob(os.path.join(root, 'codes', 'climate', '*.json')):
        try:
            with open(path, encoding='utf-8-sig') as f:
                d = json.load(f)
        except ValueError:
            skipped += 1
            continue
        letter = CONTROLLERS.get((d.get('supportedController'), d.get('commandsEncoding')))
        commands = d.get('commands')
        if not letter or not isinstance(commands, dict) or 'off' not in commands or not d.get('operationModes'):
            skipped += 1
            continue
        file_id = os.path.splitext(os.path.basename(path))[0]
        models = ';'.join(clean(m) for m in d.get('supportedModels') or [] if clean(m))
        lines.append((int(file_id) if file_id.isdigit() else 0, f"{file_id}|{letter}|{clean(d.get('manufacturer', ''))}|{models}"))
    lines.sort()
    with open(OUT, 'w', encoding='utf-8', newline='\n') as f:
        f.write(f'# SmartIR {commit}\n')
        for _, line in lines:
            f.write(line + '\n')
    print(f'{len(lines)} air conditioners, {skipped} files left out')


if __name__ == '__main__':
    main()
