import json
import shlex
from pathlib import Path
import tempfile
import unittest
import zipfile

from release_catalog import load_release_catalog, select_release_packages

ROOT = Path(__file__).resolve().parent


class ReleaseCatalogTests(unittest.TestCase):
    def test_development_build_packs_every_admitted_integration(self):
        catalog, _, _ = load_release_catalog()
        script = (ROOT / 'build.sh').read_text(encoding='utf-8')
        package_list = script.split('PLUGINS=(', 1)[1].split('\n)', 1)[0]
        packaged = set(shlex.split(package_list, comments=True))
        self.assertTrue(set(catalog['integrations']) <= packaged,
                        f"build.sh does not pack: {set(catalog['integrations']) - packaged}")

    def test_release_publisher_covers_every_catalog_identity_exactly(self):
        _, _, manifests = load_release_catalog()
        publisher = json.loads((ROOT.parent / 'packaging/catalog/publisher/runewatt-publisher.pub.json').read_text(encoding='utf-8'))
        self.assertTrue({m['id'] for m in manifests} <= set(publisher['scopes']))
        self.assertNotIn('runewatt.*', publisher['scopes'])

    def test_current_catalog_withholds_unusable_integrations(self):
        catalog, _, manifests = load_release_catalog()
        ids = {m['id'] for m in manifests}
        self.assertTrue({'alexa', 'lutron'} <= catalog['withheld'].keys())
        self.assertTrue({'runewatt.alexa', 'runewatt.lutron'}.isdisjoint(ids))
        self.assertTrue({'runewatt.hue', 'runewatt.mqtt', 'runewatt.ntfy', 'runewatt.unifi'} <= ids)

    def test_withheld_package_cannot_be_readded_by_accident(self):
        catalog = json.loads((ROOT / 'release-plugins.json').read_text(encoding='utf-8'))
        catalog['integrations'].append('alexa')
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'release-plugins.json').write_text(json.dumps(catalog), encoding='utf-8')
            with self.assertRaisesRegex(ValueError, 'Withheld'):
                load_release_catalog(root)

    def package(self, root, filename, plugin_id, version='0.1.0'):
        path = root / filename
        with zipfile.ZipFile(path, 'w') as archive:
            archive.writestr('runewatt-plugin.json', json.dumps({'id': plugin_id, 'version': version}))
        return path

    def test_old_archives_are_filtered_by_identity_not_filename(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            old = self.package(root, 'runewatt.ntfy.rwp', 'runewatt.alexa')
            good = self.package(root, 'renamed.rwp', 'runewatt.ntfy')
            unknown = self.package(root, 'unknown.rwp', 'third.party')
            theme = self.package(root, 'linen.rwp', 'runewatt.theme_linen')
            self.assertEqual(select_release_packages([old, good, unknown, theme],
                             {'runewatt.ntfy', 'runewatt.theme_linen'}), [good, theme])

    def test_duplicate_approved_packages_and_empty_catalogs_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            first = self.package(root, 'one.rwp', 'runewatt.ntfy')
            second = self.package(root, 'two.rwp', 'runewatt.ntfy')
            with self.assertRaisesRegex(ValueError, 'Duplicate'):
                select_release_packages([first, second], {'runewatt.ntfy'})
            with self.assertRaisesRegex(ValueError, 'no currently approved'):
                select_release_packages([first], {'runewatt.hue'})

    def test_restored_integration_does_not_republish_old_scaffolds(self):
        catalog, _, _ = load_release_catalog()
        floors = catalog['minimum_versions']
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            old = [self.package(root, f'old-{i}.rwp', 'runewatt.unifi', version)
                   for i, version in enumerate(['0.0.1', '0.0.2', '0.1.0-preview', 'invalid'])]
            good = self.package(root, 'current.rwp', 'runewatt.unifi', '0.1.0')
            self.assertEqual(select_release_packages([*old, good], {'runewatt.unifi'}, floors), [good])


if __name__ == '__main__':
    unittest.main()
