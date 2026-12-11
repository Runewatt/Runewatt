"""Build the explicit first-party release catalog (never development/test fixtures).

python plugins/release.py --rwp target/release/rwp --out /out/plugins
The signing secret exists only in a temporary build directory, never in the output.
"""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rwp', required=True, type=Path)
    parser.add_argument('--out', required=True, type=Path)
    parser.add_argument('--skip-build', action='store_true', help='Use already-built WASI components')
    args = parser.parse_args()
    rwp, out = args.rwp.resolve(), args.out.resolve()
    catalog = json.loads((ROOT / 'release-plugins.json').read_text())
    integrations = catalog['integrations']
    dirs = [ROOT / n / 'pkg' for n in integrations] + [ROOT / 'themes' / n / 'pkg' for n in catalog['themes']]
    manifests = [json.loads((d / 'runewatt-plugin.json').read_text()) for d in dirs]
    ids = [m['id'] for m in manifests]
    assert len(ids) == len(set(ids)) and ids
    migrations = json.loads((ROOT / 'id-migrations.json').read_text())
    assert all(id.startswith('runewatt.') for id in ids), 'Official packages use runewatt.<name>'
    assert set(migrations.values()) <= set(ids), 'Legacy aliases must name shipped packages'
    assert not any(x in n for n in integrations for x in ['fixture', 'hello', 'probe', 'malicious', 'compat', 'virtual-thermostat'])
    if not args.skip_build:
        subprocess.run(['cargo', 'build', '--release', '--locked', '--target', 'wasm32-wasip2',
                        *[arg for name in integrations for arg in ['-p', name]]], cwd=ROOT, check=True)
    out.mkdir(parents=True, exist_ok=True)
    # Refuse to mix a previous build's packages into this release.
    if any(out.iterdir()):
        raise SystemExit('Output directory must be empty')
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        subprocess.run([str(rwp), 'keygen', 'runewatt-release', '--out', str(work),
                        *[arg for id in ids for arg in ['--scope', id]]], check=True)
        packages = []
        for src, manifest in zip(dirs, manifests):
            staged = work / manifest['id']
            shutil.copytree(src, staged, ignore=shutil.ignore_patterns('plugin.wasm'))
            if src.parent.parent == ROOT:
                name = src.parent.name
                wasm = ROOT / 'target/wasm32-wasip2/release' / (name.replace('-', '_') + '.wasm')
                shutil.copyfile(wasm, staged / 'plugin.wasm')
            package = out / (manifest['id'] + '.rwp')
            subprocess.run([str(rwp), 'pack', str(staged), '-o', str(package),
                            '--key', str(work / 'runewatt-release.key.json')], check=True)
            packages.append(str(package))
        (out / 'trust').mkdir()
        shutil.copyfile(work / 'runewatt-release.pub.json', out / 'trust/runewatt-release.pub.json')
        for package in packages:
            subprocess.run([str(rwp), 'verify', package, '--trust', str(out / 'trust')], check=True)
        subprocess.run([str(rwp), 'index', *packages, '--name', 'runewatt', '--expires-in-days', '0',
                        '-o', str(out / 'index.json')], check=True)
    print(f'Bundled {len(integrations)} integrations and {len(catalog["themes"])} theme packs.')


if __name__ == '__main__':
    main()
