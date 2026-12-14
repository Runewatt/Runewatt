"""Tests for community-index.py against canned GitHub answers (no network, no rwp)."""
import hashlib
import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('community_index', Path(__file__).with_name('community-index.py'))
ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ci)

OFFICIAL = [('runewatt.hue', 'Philips Hue'), ('runewatt.awair', 'Awair'), ('dev.runewatt.examples.awair', '')]


def sha(data):
    return 'sha256:' + hashlib.sha256(data).hexdigest()


class FakeGitHub:
    def __init__(self):
        self.repos, self.api, self.files, self.calls, self.limit_after = [], {}, {}, [], None

    def add(self, rid, full, plugin_id, name=None, tag='v1.0.0', repo_id=None, runner='github-hosted', ref=None,
            fork=False, archived=False, assets=1, stars=5, asset_id=None, digest=True):
        """A repository whose latest release carries a package for `plugin_id`."""
        owner = full.split('/')[0]
        data = f'{full}:{plugin_id}:{tag}'.encode()
        url = f'https://github.com/{full}/releases/download/{tag}/{plugin_id}-1.0.0.rwp'
        self.repos.append({'id': rid, 'full_name': full, 'owner': {'login': owner}, 'private': False, 'fork': fork,
                           'archived': archived, 'stargazers_count': stars, 'forks_count': 1,
                           'pushed_at': '2026-12-01T00:00:00Z'})
        asset = {'id': asset_id or rid * 10, 'name': f'{plugin_id}-1.0.0.rwp', 'browser_download_url': url,
                 'size': len(data), 'download_count': 42, 'updated_at': f'{tag}-at',
                 **({'digest': sha(data)} if digest else {})}
        self.api[f'repos/{full}/releases'] = [
            {'tag_name': 'v9-rc', 'draft': False, 'prerelease': True, 'assets': []},
            {'tag_name': tag, 'draft': False, 'prerelease': False, 'published_at': '2026-12-10T00:00:00Z',
             'assets': [asset] * assets},
        ]
        self.files[url] = data
        Rwp.answers[data] = (
            {'repository': full, 'workflow': '.github/workflows/release.yml', 'git_ref': ref or f'refs/tags/{tag}',
             'runner_environment': runner, 'repository_id': rid if repo_id is None else repo_id},
            {'id': plugin_id, 'name': name or plugin_id.rsplit('.', 1)[-1].title(), 'description': '',
             'keywords': [], 'version': {'version': '1.0.0', 'package_sha256': sha(data),
                                         'source': {'type': 'https', 'url': url}}},
        )
        return asset

    def fork(self, full, parent, ahead):
        self.api[f'repos/{full}'] = {'default_branch': 'main', 'parent': {'full_name': parent, 'default_branch': 'main'}}
        owner = full.split('/')[0]
        self.api[f'repos/{parent}/compare/main...{owner}:main'] = {'ahead_by': ahead}

    def get(self, path, **params):
        self.calls.append(path)
        if self.limit_after is not None and len(self.calls) > self.limit_after:
            raise ci.GitHubError(403, 'API rate limit exceeded')
        if path == 'search/repositories':
            assert params['q'] == 'topic:runewatt-plugin fork:true'
            return {'items': self.repos if params['page'] == 1 else []}
        if path not in self.api:
            raise ci.GitHubError(404, 'Not Found')
        return self.api[path]

    def download(self, url, limit):
        self.calls.append(url)
        return self.files[url]

    def pause(self, seconds):
        pass


class Rwp:
    answers = {}

    def provenance(self, package, repo):
        prov, _ = self.answers[Path(package).read_bytes()]
        if prov['repository'] != repo:
            raise ValueError('certificate is for another repository')
        return prov

    def entry(self, package, url):
        _, entry = self.answers[Path(package).read_bytes()]
        return {**entry, 'version': {**entry['version'], 'source': {'type': 'https', 'url': url}}}


class CrawlTest(unittest.TestCase):
    def setUp(self):
        Rwp.answers = {}
        self.gh = FakeGitHub()
        self.state = {'ids': {}, 'releases': {}}
        self.log = []

    def crawl(self, today='2026-12-13'):
        self.log = []
        with tempfile.TemporaryDirectory() as work:
            listed = ci.crawl(self.gh, Rwp(), self.state, OFFICIAL, today, work, self.log)
        return {s['id']: s for s, _, _ in listed}

    def test_lists_a_verified_release_with_its_source_and_stats(self):
        self.gh.add(100, 'ann/rw-blinds', 'io.github.ann.blinds', archived=True)
        listed = self.crawl()
        s = listed['io.github.ann.blinds']
        self.assertEqual(s['source'], {'repo': 'ann/rw-blinds', 'repo_id': 100, 'archived': True})
        self.assertEqual(s['stats'], {'stars': 5, 'forks': 1, 'downloads': 42, 'latest_release_at': '2026-12-10T00:00:00Z',
                                      'pushed_at': '2026-12-01T00:00:00Z', 'as_of': '2026-12-13'})
        self.assertEqual(self.state['ids']['io.github.ann.blinds'], {'repo_id': 100, 'repo': 'ann/rw-blinds', 'since': '2026-12-13'})

    def test_skips_releases_that_do_not_verify(self):
        self.gh.add(1, 'a/one', 'com.a.one', repo_id=999)  # attestation from another repository id
        self.gh.add(2, 'b/two', 'com.b.two', runner='self-hosted')
        self.gh.add(3, 'c/three', 'com.c.three', ref='refs/heads/main')
        self.gh.add(4, 'd/four', 'com.d.four', assets=2)
        self.gh.add(5, 'e/five', 'com.e.five')
        self.gh.files['https://github.com/e/five/releases/download/v1.0.0/com.e.five-1.0.0.rwp'] = b'tampered'
        self.gh.repos.append({'id': 6, 'full_name': 'f/six', 'owner': {'login': 'f'}, 'private': False})
        self.assertEqual(self.crawl(), {})
        log = '\n'.join(self.log)
        for text in ('names repository id 999', 'self-hosted', 'not from the release tag', 'has 2 .rwp files',
                     'does not match the digest', 'f/six: HTTP 404'):
            self.assertIn(text, log)
        self.assertEqual(self.state['ids'], {})

    def test_refuses_runewatt_ids(self):
        self.gh.add(1, 'a/one', 'runewatt.hue')
        self.gh.add(2, 'a/two', 'runewatt.something-new')
        self.gh.add(3, 'a/three', 'dev.runewatt.examples.awair')
        self.assertEqual(self.crawl(), {})
        self.assertEqual(sum("Runewatt's own ids" in line for line in self.log), 3)

    def test_an_id_belongs_to_the_first_repository_by_id(self):
        self.gh.add(20, 'mallory/blinds', 'com.example.blinds')
        self.gh.add(10, 'ann/blinds', 'com.example.blinds')
        listed = self.crawl()
        self.assertEqual(listed['com.example.blinds']['source']['repo'], 'ann/blinds')
        self.assertIn('mallory/blinds: com.example.blinds belongs to github.com/ann/blinds', self.log)
        # Renamed (or transferred): same repository id, new name. It keeps the id.
        self.gh = FakeGitHub()
        self.gh.add(10, 'ann-org/blinds', 'com.example.blinds', tag='v1.1.0')
        self.assertIn('com.example.blinds', self.crawl('2026-12-14'))
        self.assertEqual(self.state['ids']['com.example.blinds'], {'repo_id': 10, 'repo': 'ann-org/blinds', 'since': '2026-12-13'})
        # Deleted, and a new repository made under the old name: a new id, so it doesn't get the plugin.
        self.gh = FakeGitHub()
        self.gh.add(30, 'ann/blinds', 'com.example.blinds', tag='v2.0.0')
        self.assertEqual(self.crawl(), {})
        self.assertIn('ann/blinds: com.example.blinds belongs to github.com/ann-org/blinds', self.log)

    def test_owner_namespaces(self):
        self.gh.add(1, 'mallory/x', 'io.github.ann.blinds')
        self.gh.add(2, 'Ann-Smith/y', 'io.github.ann_smith.lamps')
        listed = self.crawl()
        self.assertEqual(list(listed), ['io.github.ann_smith.lamps'])
        self.assertIn("mallory/x: io.github.ann.blinds is in another GitHub account's namespace", self.log)

    def test_forks_need_their_own_id_and_their_own_commits(self):
        self.gh.add(1, 'ann/blinds', 'com.ann.blinds')
        self.gh.add(2, 'bob/blinds', 'com.bob.blinds', fork=True)
        self.gh.fork('bob/blinds', 'ann/blinds', ahead=3)
        self.gh.add(3, 'carl/blinds', 'com.carl.blinds', fork=True)
        self.gh.fork('carl/blinds', 'ann/blinds', ahead=0)
        self.gh.add(4, 'dan/blinds', 'com.ann.blinds', fork=True)
        self.gh.fork('dan/blinds', 'ann/blinds', ahead=1)
        listed = self.crawl()
        self.assertEqual(sorted(listed), ['com.ann.blinds', 'com.bob.blinds'])
        self.assertEqual(listed['com.bob.blinds']['source']['fork_of'], 'ann/blinds')
        self.assertIn('carl/blinds: a fork of ann/blinds with no commits of its own', self.log)
        self.assertTrue(any(line.startswith('dan/blinds: a fork must use an id of its own') for line in self.log))

    def test_a_fork_cannot_take_an_unlisted_parents_id(self):
        # The parent publishes but isn't tagged, so it never claimed its id here.
        self.gh.add(1, 'ann/blinds', 'com.ann.blinds')
        parent = self.gh.repos.pop()
        self.gh.add(4, 'dan/blinds', 'com.ann.blinds', fork=True)
        self.gh.fork('dan/blinds', parent['full_name'], ahead=1)
        self.assertEqual(self.crawl(), {})

    def test_unchanged_releases_are_not_downloaded_again_and_failures_keep_the_last_good_one(self):
        asset = self.gh.add(1, 'ann/blinds', 'com.ann.blinds')
        self.crawl()
        self.gh.calls = []
        self.assertIn('com.ann.blinds', self.crawl())
        self.assertFalse(any(c.startswith('https://') for c in self.gh.calls))
        # A new release that fails to verify: the one that verified stays listed.
        self.gh.add(1, 'ann/blinds', 'com.ann.blinds', tag='v1.1.0', runner='self-hosted', asset_id=asset['id'] + 1)
        self.gh.repos.pop()
        listed = self.crawl()
        self.assertEqual(listed['com.ann.blinds']['version']['source']['url'], asset['browser_download_url'])
        self.assertIn('ann/blinds: built on a self-hosted runner; keeping v1.0.0, which verified before', self.log)

    def test_rate_limit_keeps_what_was_checked(self):
        self.gh.add(1, 'ann/blinds', 'com.ann.blinds')
        self.gh.add(2, 'bob/lamps', 'com.bob.lamps')
        self.crawl()
        self.gh.calls, self.gh.limit_after = [], 1
        self.assertEqual(sorted(self.crawl()), ['com.ann.blinds', 'com.bob.lamps'])
        self.assertIn('bob/lamps: GitHub rate limit reached, kept what was checked before', self.log)

    def test_look_alikes_are_flagged_on_the_newcomer(self):
        self.gh.add(1, 'ann/blinds', 'com.ann.blinds', name='Somfy Blinds')
        self.gh.add(2, 'eve/blinds', 'com.eve.blinds', name='S0mfy  Blinds!')
        self.gh.add(3, 'eve/hue', 'com.eve.hue', name='Philips Hue')
        self.gh.add(4, 'bob/lamps', 'com.bob.lamps', name='Lamps')
        listed = self.crawl()
        self.assertEqual(listed['com.ann.blinds']['similar_to'], [])
        self.assertEqual(listed['com.eve.blinds']['similar_to'], ['com.ann.blinds'])
        self.assertEqual(listed['com.eve.hue']['similar_to'], ['runewatt.hue'])
        self.assertEqual(listed['com.bob.lamps']['similar_to'], [])


class LookAlikeTest(unittest.TestCase):
    def test_normalize(self):
        self.assertEqual(ci.normalize('Phi1ips  Hüe'), 'phlllpshue')
        self.assertEqual(ci.normalize('Mo-dern'), ci.normalize('modem'))

    def test_looks_alike(self):
        self.assertTrue(ci.looks_alike('Awair', 'Awalr'))
        self.assertTrue(ci.looks_alike('Somfy Blinds', 'Somfy Blind'))
        self.assertFalse(ci.looks_alike('Lamps', 'Ramps Pro'))
        self.assertFalse(ci.looks_alike('Hue', 'Hub'))  # too short to tell


class RevokedTest(unittest.TestCase):
    def test_whole_plugin_revocations(self):
        revoked = [{'id': 'a', 'reason': 'x'}, {'id': 'b', 'version': '1.0.0', 'reason': 'x'}]
        self.assertTrue(ci.revoked_entirely('a', revoked))
        self.assertFalse(ci.revoked_entirely('b', revoked))


if __name__ == '__main__':
    unittest.main()
