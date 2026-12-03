"""Generate the offline MDI catalog from pinned @mdi/svg after npm ci. --check checks CI."""
import json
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
out = root / 'web/src/icons/mdi.json'
if '--check' in sys.argv:
    if not out.exists() or out.read_text(encoding='utf-8') != text:
        raise SystemExit('MDI catalog is stale. Run python scripts/icons.py and commit web/src/icons/mdi.json.')
else:
    out.write_text(text, encoding='utf-8')
print(f'{len(icons)} bundled MDI icons verified.')
