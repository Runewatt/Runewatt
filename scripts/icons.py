"""Generate the offline MDI catalog from pinned @mdi/svg after npm ci. --check checks CI.

Also writes the core set: the icons the web app, the server and the bundled plugins name in
their code (`'mdi:door'`), paths only. It ships in the app bundle so those draw at once; the
whole catalog (3 MB) still loads on first use for every other icon."""
import json
import re
import sys
from pathlib import Path
import xml.etree.ElementTree as ET

root = Path(__file__).resolve().parents[1]
package = root / 'web/node_modules/@mdi/svg'
icons = {}
for item in json.loads((package / 'meta.json').read_text(encoding='utf-8')):
    svg = ET.parse(package / 'svg' / f"{item['name']}.svg").getroot()
    icons[item['name']] = {
        'path': ' '.join(p.attrib['d'] for p in svg if p.tag.endswith('path')),
        'keywords': item['aliases'] + item['tags'],
    }
text = json.dumps(icons, separators=(',', ':'), ensure_ascii=False)

named = set()
sources = [(root / 'web/src', ('*.ts', '*.vue')), (root / 'crates', ('*.rs',)), (root / 'plugins', ('*.rs',))]
for base, globs in sources:
    for g in globs:
        for f in base.rglob(g):
            if 'node_modules' in f.parts or 'target' in f.parts or f.name.endswith('.test.ts'):
                continue
            named.update(re.findall(r"""['"]mdi:([a-z0-9-]+)['"]""", f.read_text(encoding='utf-8', errors='ignore')))
core = {n: {'path': icons[n]['path']} for n in sorted(named) if n in icons}
core_text = json.dumps(core, separators=(',', ':'), ensure_ascii=False)

outputs = [(root / 'web/src/icons/mdi.json', text), (root / 'web/src/icons/mdi-core.json', core_text)]
if '--check' in sys.argv:
    for out, want in outputs:
        if not out.exists() or out.read_text(encoding='utf-8') != want:
            raise SystemExit(f'{out.name} is stale. Run python scripts/icons.py and commit web/src/icons/.')
else:
    for out, want in outputs:
        out.write_text(want, encoding='utf-8')
print(f'{len(icons)} bundled MDI icons verified, {len(core)} in the core set.')
