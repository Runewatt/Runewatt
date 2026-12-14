"""Publish a signed catalog from the latest stable release's bundled packages.

Runs in the Pages workflow. Packages become immutable, hash-named release assets; the
small signed index is regenerated hourly. Nothing is rebuilt from an unreviewed branch.

The release build attests each package's manifest digest (docker.yml). Each package whose
attestation verifies against that workflow gets the Sigstore bundle embedded, and the index pins
the workflow for it, so servers show it as Verified. The bundle is also uploaded on its own and
named by the entry's `attestation`, so servers can check the copy bundled with a release (packed
before the release was attested, with the same manifest digest) without downloading the package.
A package without an attestation is still listed, signed, without the pin.

With --dates, each plugin's `stats.latest_release_at` is when its newest package first appeared
in a release (the file maps manifest digests to that date and is kept up to date here). Our own
plugins carry no popularity numbers, only that date.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import time
import zipfile
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'plugins'))
from release_catalog import load_release_catalog, select_release_packages

# The workflow that builds the release packages (called from release.yml on main).
BUILD_WORKFLOW = '.github/workflows/docker.yml'
BUILD_REF = 'refs/heads/main'


def run(*args):
    return subprocess.check_output([str(a) for a in args], text=True)


def attest(rwp, package, repo, work):
    """Embed the release build's attestation for `package`, if one verifies. Returns the bundle, or None."""
    manifest = work / 'attest' / (package.stem + '.json')
    manifest.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(package) as z:
        manifest.write_bytes(z.read('runewatt-plugin.json'))
    digest = 'sha256:' + hashlib.sha256(manifest.read_bytes()).hexdigest()
    found = subprocess.run(['gh', 'attestation', 'download', str(manifest), '--repo', repo],
                           cwd=manifest.parent, capture_output=True, text=True)
    bundles = manifest.parent / f'{digest}.jsonl'
    if found.returncode != 0 or not bundles.exists():
        print(f'{package.name}: no attestation ({found.stderr.strip()[:200]})')
        return None
    for i, line in enumerate(bundles.read_text().splitlines()):
        if not line.strip():
            continue
        bundle = manifest.parent / f'{package.stem}.{i}.sigstore.json'
        bundle.write_text(line)
        check = subprocess.run([str(rwp), 'verify-provenance', str(package), '--bundle', str(bundle), '--repo', repo,
                                '--workflow', BUILD_WORKFLOW, '--ref', BUILD_REF], capture_output=True, text=True)
        if check.returncode == 0:
            run(rwp, 'attach-provenance', package, bundle)
            return bundle
    print(f'{package.name}: no attestation from {BUILD_WORKFLOW} on {BUILD_REF} verified')
    return None


def server_release(release):
    """The release's update archives, for servers that update themselves (self_update.rs).

    The signed index vouches for them through GitHub's digest of each asset. None for a release
    from before update archives, or one missing a platform's digest.
    """
    version = release['tag_name'].removeprefix('v')
    archives = {}
    for platform in ('linux-amd64', 'linux-arm64'):
        name = f'runewatt-{version}-{platform}-update.tar.gz'
        asset = next((a for a in release['assets'] if a['name'] == name), None)
        if not asset or not (asset.get('digest') or '').startswith('sha256:'):
            print(f'{name}: not in the release, so servers are not offered {version}')
            return None
        archives[platform] = {'url': asset['browser_download_url'], 'sha256': asset['digest'], 'size': asset['size']}
    return {'version': version, 'archives': archives}


def release_dates(catalog, dates, released_at, today):
    """Set `stats.latest_release_at` on each plugin from `dates` (manifest digest -> date),
    adding today's packages to `dates` with the release's date."""
    for plugin in catalog['plugins']:
        newest = plugin['versions'][-1]
        when = dates.setdefault(newest['manifest_digest'], released_at)
        plugin['stats'] = {'latest_release_at': when, 'as_of': today}


def publish(rwp, out, repo, dates_path=None):
    out.mkdir(parents=True, exist_ok=True)
    release = json.loads(run('gh', 'api', f'repos/{repo}/releases/latest'))
    tag = release['tag_name']
    archives = [a for a in release['assets'] if a['name'].endswith('-linux-amd64.tar.gz')]
    if len(archives) != 1:
        raise ValueError('Expected one native amd64 release archive')
    existing = {a['name'] for a in release['assets']}
    root = Path(__file__).resolve().parent.parent
    catalog, _, approved = load_release_catalog(root / 'plugins')
    allowed_ids = {manifest['id'] for manifest in approved}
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
        # The latest published archive can predate a catalog withdrawal. Apply today's
        # admission list before signing, attesting or uploading any of its packages.
        packages = select_release_packages(sorted(pkg_dir.glob('*.rwp')), allowed_ids, catalog.get('minimum_versions'))
        key = work / 'publisher.key.json'
        key.write_text(os.environ['PLUGIN_SIGNING_KEY'])
        pins, bundles = [], {}
        for package in packages:
            bundle = attest(rwp, package, repo, work)
            if bundle:
                plugin_id = json.loads(run(rwp, 'digest', package))['id']
                pins += ['--provenance', f'{plugin_id}={repo}:{BUILD_WORKFLOW}@{BUILD_REF}']
                bundles[package.name] = bundle
            run(rwp, 'sign', package, '--key', key)
            run(rwp, 'verify', package, '--trust', root / 'packaging/catalog/publisher')
        print(f'{len(pins) // 2} of {len(packages)} packages carry verified build provenance')
        index = pkg_dir / 'index.json'
        run(rwp, 'index', *packages, *pins, '--name', 'runewatt-online', '--expires-in-days', '7', '-o', index)
        catalog = json.loads(index.read_text())

        def upload(path, asset):
            if asset not in existing:
                run('gh', 'release', 'upload', tag, path, '--repo', repo)
                existing.add(asset)
            return {'type': 'https', 'url': f'https://github.com/{repo}/releases/download/{tag}/{asset}'}

        for plugin in catalog['plugins']:
            for version in plugin['versions']:
                source = pkg_dir / Path(version['source']['path']).name
                bundle = bundles.get(source.name)
                if bundle:
                    named = work / f'{plugin["id"]}-{version["version"]}-{hashlib.sha256(bundle.read_bytes()).hexdigest()}.sigstore.json'
                    bundle.rename(named)
                    version['attestation'] = upload(named, named.name)
                digest = hashlib.sha256(source.read_bytes()).hexdigest()
                asset = f'{plugin["id"]}-{version["version"]}-{digest}.rwp'
                dest = work / asset
                source.rename(dest)
                version['source'] = upload(dest, asset)
        catalog['revoked'] = json.loads((root / 'packaging/catalog/revoked.json').read_text())
        if dates_path:
            dates = json.loads(dates_path.read_text()) if dates_path.exists() else {}
            release_dates(catalog, dates, release['published_at'], time.strftime('%Y-%m-%d', time.gmtime()))
            dates_path.write_text(json.dumps(dates, indent=2, sort_keys=True) + '\n')
        server = server_release(release)
        if server:
            catalog['server'] = server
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
    parser.add_argument('--dates', type=Path, help='release dates by manifest digest (read and updated)')
    args = parser.parse_args()
    publish(args.rwp.resolve(), args.out, args.repo, args.dates)
