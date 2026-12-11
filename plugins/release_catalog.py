"""The same catalog admission rules for bundled and online packages."""
import json
from pathlib import Path
import re
import zipfile


def read_json(path):
    return json.loads(path.read_text(encoding='utf-8'))


def stable_version(value):
    match = re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:\+[0-9A-Za-z.-]+)?', str(value))
    return tuple(map(int, match.groups())) if match else ()


def version_allowed(manifest, minimum_versions):
    minimum = minimum_versions.get(manifest['id'])
    return minimum is None or stable_version(manifest.get('version')) >= stable_version(minimum)


def load_release_catalog(root=None):
    root = root or Path(__file__).resolve().parent
    catalog = read_json(root / 'release-plugins.json')
    integrations, themes = catalog['integrations'], catalog['themes']
    withheld = catalog.get('withheld', {})
    names = [*integrations, *themes, *withheld]
    if any(not isinstance(n, str) or not re.fullmatch(r'[a-z0-9]+(?:-[a-z0-9]+)*', n) for n in names):
        raise ValueError('Invalid catalog directory name')
    if set(integrations) & set(withheld):
        raise ValueError('Withheld integrations cannot be released')
    if any(not isinstance(reason, str) or not reason.strip() for reason in withheld.values()):
        raise ValueError('Every withheld integration needs a reason')
    dirs = [root / n / 'pkg' for n in integrations] + [root / 'themes' / n / 'pkg' for n in themes]
    manifests = [read_json(d / 'runewatt-plugin.json') for d in dirs]
    ids = [m['id'] for m in manifests]
    if not ids or len(ids) != len(set(ids)) or any(not id.startswith('runewatt.') for id in ids):
        raise ValueError('Release packages need unique official IDs')
    minimum_versions = catalog.get('minimum_versions', {})
    if not set(minimum_versions) <= set(ids) or not all(stable_version(v) for v in minimum_versions.values()):
        raise ValueError('Minimum versions must name approved packages and stable versions')
    if not all(version_allowed(m, minimum_versions) for m in manifests):
        raise ValueError('A release package is below its minimum approved version')
    if any(word in m.get('description', '').lower() for m in manifests for word in ['scaffold', 'nonfunctional preview']):
        raise ValueError('Nonfunctional previews cannot be released')
    if any(word in n for n in integrations for word in ['fixture', 'hello', 'probe', 'malicious', 'compat', 'virtual-thermostat']):
        raise ValueError('Development fixtures cannot be released')
    withheld_ids = {read_json(root / n / 'pkg/runewatt-plugin.json')['id'] for n in withheld}
    if set(ids) & withheld_ids:
        raise ValueError('A withheld package ID is present in the release')
    # Keep aliases for previously shipped packages: removing a catalog entry must not
    # break the identities or saved settings of existing installations.
    if not set(read_json(root / 'id-migrations.json').values()) <= set(ids) | withheld_ids:
        raise ValueError('Legacy aliases must name current or explicitly withheld packages')
    return catalog, dirs, manifests


def select_release_packages(packages, allowed_ids, minimum_versions=None):
    """Filter old release archives by manifest ID, never by a trusted-looking filename."""
    selected, seen = [], set()
    for package in packages:
        with zipfile.ZipFile(package) as archive:
            manifest = json.loads(archive.read('runewatt-plugin.json'))
        plugin_id = manifest['id']
        if plugin_id not in allowed_ids or not version_allowed(manifest, minimum_versions or {}):
            continue
        if any(word in manifest.get('description', '').lower() for word in ['scaffold', 'nonfunctional preview']):
            continue
        if plugin_id in seen:
            raise ValueError(f'Duplicate release package: {plugin_id}')
        seen.add(plugin_id)
        selected.append(package)
    if not selected:
        raise ValueError('Release has no currently approved packages')
    return selected
