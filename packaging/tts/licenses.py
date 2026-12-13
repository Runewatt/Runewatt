"""Snapshot the pinned helper's dependency notices: --source /path/to/pocket-tts (the Azazel Labs fork).

Matches the Dockerfile's build, which leaves out the default `download` feature."""
import argparse
import json
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--source', type=Path, required=True)
args = parser.parse_args()
source = args.source.resolve()
meta = json.loads(subprocess.check_output(['cargo', 'metadata', '--locked', '--no-default-features', '--format-version', '1'], cwd=source / 'rust'))
nodes = {n['id']: n for n in meta['resolve']['nodes']}
todo, seen = list(meta['workspace_members']), set()
while todo:
    id = todo.pop()
    if id in seen:
        continue
    seen.add(id)
    todo += [d['pkg'] for d in nodes[id]['deps'] if any(k['kind'] is None for k in d['dep_kinds'])]
packages, texts = [], []
for package in meta['packages']:
    if package['id'] not in seen:
        continue
    directory = Path(package['manifest_path']).parent
    files = [p for p in directory.iterdir() if p.is_file() and p.name.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'UNLICENSE'))]
    if package['name'] == 'pocket-tts':
        files.append(source / 'LICENSE')
    ids = []
    for file in sorted(set(files)):
        text = file.read_text(encoding='utf-8', errors='replace')
        if text not in texts:
            texts.append(text)
        ids.append(texts.index(text))
    packages.append(dict(name=package['name'], version=package['version'], license=package['license'],
                         url=package['repository'] or package['homepage'] or f'https://crates.io/crates/{package["name"]}',
                         texts=ids))
revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=source, text=True).strip()
(Path(__file__).parent / 'dependencies.json').write_text(json.dumps(dict(revision=revision, packages=packages, texts=texts), indent=2) + '\n')
