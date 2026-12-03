"""Publish a signed catalog from the latest stable release's bundled packages.

Runs in the Pages workflow. Packages become immutable, hash-named release assets; the
small signed index is regenerated hourly. Nothing is rebuilt from an unreviewed branch.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile


def run(*args):
    return subprocess.check_output([str(a) for a in args], text=True)


def publish(rwp, out, repo):
    out.mkdir(parents=True, exist_ok=True)
    release = json.loads(run('gh', 'api', f'repos/{repo}/releases/latest'))
    tag = release['tag_name']
    archives = [a for a in release['assets'] if a['name'].endswith('-linux-amd64.tar.gz')]
    if len(archives) != 1:
        raise ValueError('Expected one native amd64 release archive')
    existing = {a['name'] for a in release['assets']}
    root = Path(__file__).resolve().parent.parent
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        run('gh', 'release', 'download', tag, '--repo', repo, '--pattern', archives[0]['name'], '--dir', work)
        archive = work / archives[0]['name']
        # GitHub's release-asset digest authenticates the download; never extract arbitrary paths.
        expected = archives[0].get('digest')
        if not expected or expected != 'sha256:' + hashlib.sha256(archive.read_bytes()).hexdigest():
            raise ValueError('Release archive digest mismatch or missing digest')
        pkg_dir = work / 'packages'
        pkg_dir.mkdir()
        with tarfile.open(archive) as tar:
            for member in tar:
                path = Path(member.name)
                if member.isfile() and path.parent.name == 'plugins' and path.suffix == '.rwp':
                    (pkg_dir / path.name).write_bytes(tar.extractfile(member).read())
        packages = sorted(pkg_dir.glob('*.rwp'))
        if not packages:
            raise ValueError('Release has no bundled plugins')
        key = work / 'publisher.key.json'
        key.write_text(os.environ['PLUGIN_SIGNING_KEY'])
        for package in packages:
            run(rwp, 'sign', package, '--key', key)
            run(rwp, 'verify', package, '--trust', root / 'packaging/catalog/publisher')
        index = pkg_dir / 'index.json'
        run(rwp, 'index', *packages, '--name', 'runewatt-online', '--expires-in-days', '7', '-o', index)
        catalog = json.loads(index.read_text())
        for plugin in catalog['plugins']:
            for version in plugin['versions']:
                source = pkg_dir / Path(version['source']['path']).name
                digest = hashlib.sha256(source.read_bytes()).hexdigest()
                asset = f'{plugin["id"]}-{version["version"]}-{digest}.rwp'
                dest = work / asset
                source.rename(dest)
                if asset not in existing:
                    run('gh', 'release', 'upload', tag, dest, '--repo', repo)
                version['source'] = {'type': 'https', 'url': f'https://github.com/{repo}/releases/download/{tag}/{asset}'}
        catalog['revoked'] = json.loads((root / 'packaging/catalog/revoked.json').read_text())
        index.write_text(json.dumps(catalog, indent=2) + '\n')
        key.write_text(os.environ['INDEX_SIGNING_KEY'])
        run(rwp, 'index', 'sign', index, '--key', key)
        run(rwp, 'index', 'verify', index, '--trust', root / 'packaging/catalog/index')
        import shutil
        shutil.copyfile(index, out / 'index.json')
        shutil.copyfile(str(index) + '.sig', out / 'index.json.sig')
    print(f'Published {len(catalog["plugins"])} plugins from {tag}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rwp', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--repo', default='Runewatt/Runewatt')
    args = parser.parse_args()
    publish(args.rwp.resolve(), args.out, args.repo)
