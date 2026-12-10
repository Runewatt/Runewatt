#!/usr/bin/env python3
"""Builds plugins/ir/catalog/flipper-irdb.txt, the IR plugin's code catalog, from a
checkout of Flipper-IRDB (https://github.com/Lucaslhm/Flipper-IRDB, CC0 1.0).

    git clone --depth 1 https://github.com/Lucaslhm/Flipper-IRDB /tmp/irdb
    python3 scripts/ir-catalog.py /tmp/irdb

Keeps the protocol-coded signals (address and command) of every remote; raw timing
captures are left out, they'd make the catalog ten times bigger. Remotes with no
protocol-coded signal, and exact duplicates, are skipped.
"""
import os
import subprocess
import sys

# Protocol letters, read back by plugins/ir/src/catalog.rs.
PROTOCOLS = {
    'NEC': 'N', 'NECext': 'X', 'NEC42': '4', 'NEC42ext': 'E', 'Samsung32': 'S',
    'SIRC': 'Y', 'SIRC15': 'F', 'SIRC20': 'T', 'RC5': '5', 'RC5X': 'Z', 'RC6': '6',
    'RCA': 'R', 'Kaseikyo': 'K', 'Pioneer': 'P',
}
# Address and command widths in bits (runewatt-ir's PROTOCOLS); entries that don't fit are
# mistakes in the source file and are left out.
BITS = {
    'NEC': (8, 8), 'NECext': (16, 16), 'NEC42': (13, 8), 'NEC42ext': (26, 16), 'Samsung32': (8, 8),
    'SIRC': (5, 7), 'SIRC15': (8, 7), 'SIRC20': (13, 7), 'RC5': (5, 6), 'RC5X': (5, 7), 'RC6': (8, 8),
    'RCA': (4, 8), 'Kaseikyo': (26, 10), 'Pioneer': (8, 8),
}
OUT = os.path.join(os.path.dirname(__file__), '..', 'plugins', 'ir', 'catalog', 'flipper-irdb.txt')


def signals(text):
    names = set()
    for block in text.split('#'):
        kv = {}
        for line in block.splitlines():
            if ':' in line:
                k, v = line.split(':', 1)
                kv[k.strip()] = v.strip()
        if kv.get('type') != 'parsed' or kv.get('protocol') not in PROTOCOLS:
            continue
        try:
            address = int.from_bytes(bytes.fromhex(kv['address'].replace(' ', '')), 'little')
            command = int.from_bytes(bytes.fromhex(kv['command'].replace(' ', '')), 'little')
        except (KeyError, ValueError):
            continue
        abits, cbits = BITS[kv['protocol']]
        if address >> abits or command >> cbits:
            continue
        name = ''.join(c for c in kv.get('name', '') if c not in '=;|\t').strip()
        if not name or name.lower() in names:
            continue
        names.add(name.lower())
        yield f"{name}={PROTOCOLS[kv['protocol']]}{address:x}.{command:x}"


def main(root):
    commit = subprocess.run(['git', '-C', root, 'log', '-1', '--format=%h %cs'], capture_output=True, text=True).stdout.strip()
    lines, seen = [], set()
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(d for d in dirnames if not d.startswith(('.', '_')))
        for f in sorted(filenames):
            if not f.endswith('.ir'):
                continue
            rel = os.path.relpath(os.path.join(dirpath, f), root).replace(os.sep, '/')[:-3]
            *where, model = rel.split('/')
            with open(os.path.join(dirpath, f), encoding='utf-8', errors='replace') as fh:
                body = ';'.join(signals(fh.read()))
            if not body or body in seen or not where:
                continue
            seen.add(body)
            lines.append(f"{'/'.join(where)}|{model}|{body}")
    head = [
        f'# IR remotes from Flipper-IRDB (https://github.com/Lucaslhm/Flipper-IRDB), CC0 1.0, at {commit}.',
        '# Made by scripts/ir-catalog.py. One remote per line: category/brand|model|name=code;...',
        '# A code is a protocol letter, then address.command in hex (see plugins/ir/src/catalog.rs).',
    ]
    with open(OUT, 'w', encoding='utf-8', newline='\n') as fh:
        fh.write('\n'.join(head + lines) + '\n')
    print(f'{len(lines)} remotes -> {os.path.normpath(OUT)}')


if __name__ == '__main__':
    main(sys.argv[1])
