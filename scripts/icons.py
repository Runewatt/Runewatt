"""Generate offline catalogs from pinned MDI, Simple Icons and Lucide after npm ci.

Also writes the core set: the icons the web app, the server and the bundled plugins name in
their code (`'mdi:door'`), paths only. Those draw at once; full catalogs load on demand.
--check verifies every generated catalog in CI."""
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
catalogs = {'mdi': icons}

# Simple Icons' collection is CC0, but some entries declare different upstream terms.
# Exclude those entries; preserve the upstream disclaimer alongside the About licenses.
simple = root / 'web/node_modules/simple-icons'
brands = {}
for item in json.loads((simple / 'data/simple-icons.json').read_text(encoding='utf-8')):
    if item.get('license', {}).get('type', 'CC0-1.0') != 'CC0-1.0':
        continue
    svg = ET.parse(simple / 'icons' / f"{item['slug']}.svg").getroot()
    brands[item['slug']] = {
        'path': ' '.join(p.attrib['d'] for p in svg if p.tag.endswith('path')),
        'keywords': [item['title']] + item.get('aliases', {}).get('aka', []),
    }
catalogs['si'] = brands


def shape_path(tag, attrs):
    """Convert Lucide's inert 24x24 primitives to our path-only format."""
    a = {k: float(v) for k, v in attrs.items() if k not in ('d', 'points', 'key')}
    if tag == 'path':
        # Each separate SVG path starts at (0,0), even when its first move is relative.
        return 'M' + attrs['d'][1:]
    if tag == 'line':
        return f"M{a['x1']} {a['y1']}L{a['x2']} {a['y2']}"
    if tag == 'polyline':
        coordinates = re.split(r'[\s,]+', attrs['points'].strip())
        if len(coordinates) % 2:
            raise ValueError('A polyline must contain coordinate pairs')
        return 'M' + ' L'.join(' '.join(coordinates[i:i+2]) for i in range(0, len(coordinates), 2))
    if tag in ('circle', 'ellipse'):
        x, y = a['cx'], a['cy']
        rx, ry = (a['r'], a['r']) if tag == 'circle' else (a['rx'], a['ry'])
        return f'M{x-rx} {y}a{rx} {ry} 0 1 0 {2*rx} 0a{rx} {ry} 0 1 0 {-2*rx} 0Z'
    if tag == 'rect':
        x, y, w, h = a.get('x', 0), a.get('y', 0), a['width'], a['height']
        rx = min(a.get('rx', a.get('ry', 0)), w / 2)
        ry = min(a.get('ry', a.get('rx', 0)), h / 2)
        if not rx or not ry:
            return f'M{x} {y}h{w}v{h}h{-w}Z'
        return (f'M{x+rx} {y}h{w-2*rx}a{rx} {ry} 0 0 1 {rx} {ry}'
                f'v{h-2*ry}a{rx} {ry} 0 0 1 {-rx} {ry}'
                f'h{2*rx-w}a{rx} {ry} 0 0 1 {-rx} {-ry}'
                f'v{2*ry-h}a{rx} {ry} 0 0 1 {rx} {-ry}Z')
    raise ValueError(f'Unsupported Lucide shape: {tag}')


lucide = root / 'web/node_modules/lucide-static'
tags = json.loads((lucide / 'tags.json').read_text(encoding='utf-8'))
catalogs['lucide'] = {
    name: {'path': ' '.join(shape_path(tag, attrs) for tag, attrs in nodes), 'keywords': tags.get(name, [])}
    for name, nodes in json.loads((lucide / 'icon-nodes.json').read_text(encoding='utf-8')).items()
    # Mixed fills need a richer renderer; don't silently change their appearance.
    if all(set(attrs) <= {'d', 'cx', 'cy', 'r', 'rx', 'ry', 'x', 'y', 'width', 'height',
                          'x1', 'x2', 'y1', 'y2', 'points', 'key'} for _, attrs in nodes)
}

named = set()
sources = [(root / 'web/src', ('*.ts', '*.vue')), (root / 'crates', ('*.rs',)), (root / 'plugins', ('*.rs',))]
for base, globs in sources:
    for g in globs:
        for f in base.rglob(g):
            if 'node_modules' in f.parts or 'target' in f.parts or f.name.endswith('.test.ts'):
                continue
            named.update(re.findall(r"""['"]((?:mdi|si|lucide):[a-z0-9-]+)['"]""", f.read_text(encoding='utf-8', errors='ignore')))

outputs = []
for namespace, catalog in catalogs.items():
    core = {n: {'path': g['path']} for n, g in sorted(catalog.items()) if f'{namespace}:{n}' in named}
    for suffix, data in [('', catalog), ('-core', core)]:
        outputs.append((root / f'web/src/icons/{namespace}{suffix}.json',
                        json.dumps(data, separators=(',', ':'), ensure_ascii=False)))
if '--check' in sys.argv:
    for out, want in outputs:
        if not out.exists() or out.read_text(encoding='utf-8') != want:
            raise SystemExit(f'{out.name} is stale. Run python scripts/icons.py and commit web/src/icons/.')
else:
    for out, want in outputs:
        out.write_text(want, encoding='utf-8')
print('Bundled icons verified: ' + ', '.join(f'{ns}: {len(c)}' for ns, c in catalogs.items()))
