"""Find community plugins on GitHub and publish them as a signed catalog, with nobody in the loop.

Runs once a day in the Pages workflow (pages.yml) with the workflow's own GITHUB_TOKEN:

1. Search GitHub for public repositories with the `runewatt-plugin` topic.
2. Read each one's latest release. It must carry exactly one `.rwp` package (what the plugin
   template's release workflow publishes) with a GitHub build attestation embedded, made by a
   workflow of that same repository, on a GitHub-hosted runner, for that release's tag. The
   attestation names the repository by its immutable id, which must be the id GitHub reports
   for the repository today.
3. Apply the id rules: one repository per plugin id, held by repository id (first seen keeps it,
   so a rename or transfer keeps working and a new repository under a deleted one's name does
   not); Runewatt's own ids are never accepted; `io.github.<owner>.` ids only from that owner;
   a fork only with an id of its own and commits of its own.
4. Flag look-alikes of plugins listed before it, and gather public stats.
5. Build the index with `rwp index build`, sign it with the index key and check the signature.

Anything that doesn't pass is left out and logged. A release that fails while an earlier one of
the same repository passed keeps the earlier one listed. State lives in the `catalog-data`
branch (see pages.yml): `ids.json` (who holds each id, never pruned), `releases.json` (what was
verified, so unchanged releases aren't downloaded again) and the published index.

Nothing here is a person's judgment. Abuse is handled by `packaging/catalog/community-revoked.json`
(revocations servers apply) and nothing else.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request

ROOT = Path(__file__).resolve().parent.parent
TOPIC = 'runewatt-plugin'
INDEX_NAME = 'runewatt-community'
# The most search results GitHub returns for one query (10 pages of 100).
SEARCH_PAGES = 10
# The same cap the server puts on a package download (runewatt-pkg PackageLimits).
MAX_PACKAGE_BYTES = 64 << 20
# Our own namespaces: never from a community repository.
RESERVED_PREFIXES = ('runewatt.', 'dev.runewatt.')


class GitHubError(Exception):
    def __init__(self, status, message):
        super().__init__(f'HTTP {status}: {message}')
        self.status = status

    @property
    def rate_limited(self):
        return self.status in (403, 429) and 'rate limit' in str(self).lower()


class GitHub:
    """The few REST calls the crawl makes. Tests replace it with canned answers."""

    def __init__(self, token, api='https://api.github.com'):
        self.token, self.api = token, api

    def _open(self, url, accept):
        req = urllib.request.Request(url, headers={
            'Accept': accept, 'X-GitHub-Api-Version': '2022-11-28', 'User-Agent': 'runewatt-community-index',
            **({'Authorization': f'Bearer {self.token}'} if self.token and url.startswith(self.api) else {}),
        })
        try:
            return urllib.request.urlopen(req, timeout=60)
        except urllib.error.HTTPError as e:
            raise GitHubError(e.code, e.read(500).decode('utf-8', 'replace')) from None
        except (urllib.error.URLError, TimeoutError) as e:
            raise GitHubError(0, str(e)) from None

    def get(self, path, **params):
        url = f'{self.api}/{path}' + (f'?{urllib.parse.urlencode(params)}' if params else '')
        with self._open(url, 'application/vnd.github+json') as r:
            return json.load(r)

    def download(self, url, limit):
        with self._open(url, 'application/octet-stream') as r:
            data = r.read(limit + 1)
        if len(data) > limit:
            raise GitHubError(413, f'larger than {limit} bytes')
        return data

    def pause(self, seconds):
        time.sleep(seconds)


class Rwp:
    """The checks done by `rwp`, the same code servers run. Tests replace it."""

    def __init__(self, rwp):
        self.rwp = str(rwp)

    def _run(self, *args):
        p = subprocess.run([self.rwp, *map(str, args)], capture_output=True, text=True)
        if p.returncode != 0:
            raise ValueError((p.stderr or p.stdout).strip().splitlines()[-1] if (p.stderr or p.stdout).strip() else 'failed')
        return p.stdout

    def provenance(self, package, repo):
        """The verified attestation embedded in `package`, for any workflow of `repo` from a tag."""
        return json.loads(self._run('verify-provenance', package, '--repo', repo))

    def entry(self, package, url):
        return json.loads(self._run('index', 'entry', package, '--url', url))


# --------------------------------------------------------------------------- look-alikes

# Characters people swap in to make one name pass for another.
CONFUSABLES = str.maketrans({'0': 'o', '1': 'l', 'i': 'l', '|': 'l', '3': 'e', '4': 'a', '5': 's', '7': 't',
                             '8': 'b', '9': 'g', '$': 's', '@': 'a'})


def normalize(text):
    """Lowercase, unaccented, confusables folded, without punctuation or spaces."""
    text = unicodedata.normalize('NFKD', text.lower())
    text = ''.join(c for c in text if not unicodedata.combining(c))
    text = text.replace('rn', 'm').replace('vv', 'w').replace('cl', 'd')
    return re.sub(r'[^a-z0-9]', '', text.translate(CONFUSABLES))


def distance(a, b, cap=3):
    """Levenshtein distance, stopping early past `cap`."""
    if abs(len(a) - len(b)) > cap:
        return cap + 1
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (ca != cb)))
        if min(cur) > cap:
            return cap + 1
        prev = cur
    return prev[-1]


def looks_alike(a, b):
    a, b = normalize(a), normalize(b)
    if not a or not b:
        return False
    if a == b:
        return True
    # Short names differ legitimately by a letter; longer ones by two only when made to look alike.
    return distance(a, b) <= (1 if min(len(a), len(b)) < 10 else 2) and min(len(a), len(b)) >= 4


def similar(plugin_id, name, earlier):
    """Ids of `earlier` [(id, name)] that this plugin's id or name resembles."""
    tail = plugin_id.rsplit('.', 1)[-1]
    out = []
    for other_id, other_name in earlier:
        if other_id == plugin_id:
            continue
        if looks_alike(name, other_name) or looks_alike(plugin_id, other_id) or \
                (len(normalize(tail)) >= 4 and looks_alike(tail, other_id.rsplit('.', 1)[-1]) and looks_alike(name, other_name or tail)):
            out.append(other_id)
    return sorted(set(out))


# --------------------------------------------------------------------------- id rules

def reserved(plugin_id, official_ids):
    return plugin_id.startswith(RESERVED_PREFIXES) or plugin_id in official_ids


def owner_namespace_ok(plugin_id, owner):
    """`io.github.<owner>.…` ids belong to that GitHub account's repositories."""
    parts = plugin_id.split('.')
    if len(parts) < 4 or parts[:2] != ['io', 'github']:
        return True
    fold = lambda s: s.lower().replace('-', '_')
    return fold(parts[2]) == fold(owner)


# --------------------------------------------------------------------------- crawl

def search(gh, log):
    """Every public repository with the topic, forks and archived ones included."""
    repos, page = {}, 1
    while page <= SEARCH_PAGES:
        found = gh.get('search/repositories', q=f'topic:{TOPIC} fork:true', per_page=100, page=page)
        for item in found.get('items', []):
            if not item.get('private'):
                repos[item['id']] = item
        if len(found.get('items', [])) < 100:
            break
        page += 1
        gh.pause(3)  # the Search API allows 30 requests a minute
    if page > SEARCH_PAGES:
        log.append(f'search stopped at {SEARCH_PAGES * 100} results')
    return [repos[k] for k in sorted(repos)]


def latest_release(releases):
    return next((r for r in releases if not r.get('draft') and not r.get('prerelease')), None)


def package_assets(release):
    return [a for a in release.get('assets', []) if a['name'].lower().endswith('.rwp')]


def fork_parent(gh, repo):
    """(`owner/repo` of the parent, commits the fork has of its own, package file names in the
    parent's latest release)."""
    full = gh.get(f'repos/{repo["full_name"]}')
    parent = full.get('parent') or {}
    if not parent:
        return None, 0, []
    cmp = gh.get(f'repos/{parent["full_name"]}/compare/'
                 f'{urllib.parse.quote(parent["default_branch"], safe="")}...'
                 f'{urllib.parse.quote(repo["owner"]["login"], safe="")}:'
                 f'{urllib.parse.quote(full["default_branch"], safe="")}')
    if int(cmp.get('ahead_by', 0)) < 1:
        return parent['full_name'], 0, []
    release = latest_release(gh.get(f'repos/{parent["full_name"]}/releases', per_page=30))
    return parent['full_name'], int(cmp['ahead_by']), [a['name'] for a in package_assets(release or {})]


def verify_release(gh, rwp, repo, release, work):
    """Download and check the release's package. Returns the cache record, or raises ValueError."""
    full = repo['full_name']
    assets = package_assets(release)
    if len(assets) != 1:
        raise ValueError(f'release {release["tag_name"]} has {len(assets)} .rwp files; it needs exactly one')
    asset = assets[0]
    prefix = f'https://github.com/{full}/releases/download/'.lower()
    if not asset['browser_download_url'].lower().startswith(prefix):
        raise ValueError(f'{asset["browser_download_url"]} is not a release file of {full}')
    if asset.get('size', 0) > MAX_PACKAGE_BYTES:
        raise ValueError(f'{asset["name"]} is larger than {MAX_PACKAGE_BYTES >> 20} MiB')
    data = gh.download(asset['browser_download_url'], MAX_PACKAGE_BYTES)
    sha = 'sha256:' + hashlib.sha256(data).hexdigest()
    if asset.get('digest') and asset['digest'] != sha:
        raise ValueError(f'{asset["name"]} does not match the digest GitHub reports')
    path = Path(work) / f'{repo["id"]}.rwp'
    path.write_bytes(data)
    try:
        prov = rwp.provenance(path, full)
    except ValueError as e:
        raise ValueError(f'build attestation: {e}') from None
    if prov.get('repository_id') != repo['id']:
        raise ValueError(f'the attestation names repository id {prov.get("repository_id")}, not {repo["id"]}')
    if prov.get('runner_environment') != 'github-hosted':
        raise ValueError('built on a self-hosted runner')
    if prov.get('git_ref') != f'refs/tags/{release["tag_name"]}':
        raise ValueError(f'built from {prov.get("git_ref")}, not from the release tag {release["tag_name"]}')
    entry = rwp.entry(path, asset['browser_download_url'])
    if entry['version']['package_sha256'] != sha:
        raise ValueError('package digest changed while checking it')
    return {'asset_id': asset['id'], 'asset_updated_at': asset.get('updated_at'), 'sha256': sha,
            'tag': release['tag_name'], 'workflow': prov['workflow'], 'released_at': release.get('published_at'),
            'entry': entry}


def downloads(releases):
    return sum(a.get('download_count', 0) for r in releases for a in package_assets(r))


def crawl(gh, rwp, state, official, today, work, log):
    """One pass. `state` has `ids` and `releases`; `official` is [(id, name)] of Runewatt's own
    plugins and its id migrations. Returns [(snippet, repo, workflow)] in listing order."""
    ids, cache = state['ids'], state['releases']
    official_ids = {i for i, _ in official}
    listed, limited = [], False
    for repo in search(gh, log):
        full, rid = repo['full_name'], repo['id']
        cached = cache.get(str(rid))
        record = None
        if limited:
            record = cached
            log.append(f'{full}: GitHub rate limit reached, kept what was checked before' if cached else
                       f'{full}: GitHub rate limit reached, not checked')
        else:
            try:
                fork_of, parent_packages = None, []
                if repo.get('fork'):
                    fork_of, ahead, parent_packages = fork_parent(gh, repo)
                    if fork_of and ahead < 1:
                        raise ValueError(f'a fork of {fork_of} with no commits of its own')
                releases = gh.get(f'repos/{full}/releases', per_page=30)
                release = latest_release(releases)
                if not release:
                    raise ValueError('no published release')
                assets = package_assets(release)
                same = cached and len(assets) == 1 and cached['asset_id'] == assets[0]['id'] and \
                    cached.get('asset_updated_at') == assets[0].get('updated_at') and \
                    (not assets[0].get('digest') or assets[0]['digest'] == cached['sha256'])
                try:
                    record = cached if same else verify_release(gh, rwp, repo, release, work)
                except ValueError as e:
                    if not cached:
                        raise
                    log.append(f'{full}: {e}; keeping {cached["tag"]}, which verified before')
                    record = cached
                if any(name.startswith(record['entry']['id'] + '-') for name in parent_packages):
                    raise ValueError(f'a fork must use an id of its own, not {record["entry"]["id"]} of github.com/{fork_of}')
                record = {**record, 'fork_of': fork_of, 'downloads': downloads(releases)}
                cache[str(rid)] = record
            except GitHubError as e:
                # GitHub had trouble, not the plugin: what verified before stays listed.
                limited = e.rate_limited
                record = cached
                log.append(f'{full}: {e}' + ('; kept what was checked before' if record else ''))
            except ValueError as e:
                record = None
                log.append(f'{full}: {e}')
        if not record:
            continue
        entry = record['entry']
        pid = entry['id']
        if reserved(pid, official_ids):
            log.append(f'{full}: {pid} is one of Runewatt\'s own ids')
            continue
        holder = ids.get(pid)
        if holder and holder['repo_id'] != rid:
            if record.get('fork_of') and holder['repo'].lower() == record['fork_of'].lower():
                log.append(f'{full}: a fork must use an id of its own, not {pid} of github.com/{holder["repo"]}')
            else:
                log.append(f'{full}: {pid} belongs to github.com/{holder["repo"]}')
            continue
        if not holder and not owner_namespace_ok(pid, repo['owner']['login']):
            log.append(f'{full}: {pid} is in another GitHub account\'s namespace')
            continue
        if any(other['id'] == pid for other, _, _ in listed):
            log.append(f'{full}: {pid} is listed from another repository already')
            continue
        ids[pid] = {'repo_id': rid, 'repo': full, 'since': (holder or {}).get('since', today)}
        source = {'repo': full, 'repo_id': rid}
        if record.get('fork_of'):
            source['fork_of'] = record['fork_of']
        if repo.get('archived'):
            source['archived'] = True
        stats = {'stars': repo.get('stargazers_count', 0), 'forks': repo.get('forks_count', 0),
                 'downloads': record.get('downloads', 0), 'latest_release_at': record.get('released_at'),
                 'pushed_at': repo.get('pushed_at'), 'as_of': today}
        snippet = {**entry, 'source': source, 'stats': {k: v for k, v in stats.items() if v is not None}}
        listed.append((snippet, full, record['workflow']))
    # Look-alikes: each plugin is compared with Runewatt's own and with those that held their id
    # first, so the original is never the one flagged.
    listed.sort(key=lambda x: (ids[x[0]['id']]['since'], x[0]['source']['repo_id']))
    earlier = list(official)
    for snippet, _, _ in listed:
        snippet['similar_to'] = similar(snippet['id'], snippet['name'], earlier)
        if snippet['similar_to']:
            log.append(f'{snippet["source"]["repo"]}: {snippet["id"]} looks like {", ".join(snippet["similar_to"])}')
        earlier.append((snippet['id'], snippet['name']))
    return listed


def revoked_entirely(plugin_id, revoked):
    return any(r['id'] == plugin_id and not r.get('version') and not r.get('manifest_digest') for r in revoked)


def official_plugins(official_index, migrations):
    out = [(p['id'], p['name']) for p in json.loads(Path(official_index).read_text())['plugins']] if official_index else []
    for old, new in migrations.items():
        out += [(old, ''), (new, '')]
    return out


def build(rwp, listed, revoked_path, out, key, trust):
    revoked = json.loads(Path(revoked_path).read_text())
    with tempfile.TemporaryDirectory() as tmp:
        args, n = [], 0
        for snippet, repo, workflow in listed:
            if revoked_entirely(snippet['id'], revoked):
                continue
            path = Path(tmp) / f'{n}.json'
            path.write_text(json.dumps(snippet))
            args += ['--entry', path, '--provenance', f'{snippet["id"]}={repo}:{workflow}']
            n += 1
        subprocess.run([rwp, 'index', 'build', *map(str, args), '--name', INDEX_NAME, '--expires-in-days', '7',
                        '--revoked', revoked_path, '-o', out], check=True)
        if key:
            keyfile = Path(tmp) / 'index.key.json'
            keyfile.write_text(key)
            subprocess.run([rwp, 'index', 'sign', out, '--key', keyfile], check=True)
            subprocess.run([rwp, 'index', 'verify', out, '--trust', trust], check=True)
    return n


def load_json(path, default):
    return json.loads(path.read_text()) if path.exists() else default


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--rwp', type=Path, required=True)
    parser.add_argument('--state', type=Path, required=True, help='the catalog-data checkout')
    parser.add_argument('--official', type=Path, help="the official catalog's index.json, for reserved ids and look-alikes")
    args = parser.parse_args()
    state_dir = args.state
    state_dir.mkdir(parents=True, exist_ok=True)
    state = {'ids': load_json(state_dir / 'ids.json', {}), 'releases': load_json(state_dir / 'releases.json', {})}
    migrations = json.loads((ROOT / 'plugins/id-migrations.json').read_text())
    official = official_plugins(args.official, migrations)
    gh = GitHub(os.environ.get('GH_TOKEN') or os.environ.get('GITHUB_TOKEN'))
    log = []
    today = time.strftime('%Y-%m-%d', time.gmtime())
    with tempfile.TemporaryDirectory() as work:
        listed = crawl(gh, Rwp(args.rwp.resolve()), state, official, today, work, log)
    (state_dir / 'ids.json').write_text(json.dumps(state['ids'], indent=2, sort_keys=True) + '\n')
    (state_dir / 'releases.json').write_text(json.dumps(state['releases'], indent=2, sort_keys=True) + '\n')
    n = build(args.rwp.resolve(), listed, ROOT / 'packaging/catalog/community-revoked.json',
              state_dir / 'community.json', os.environ.get('INDEX_SIGNING_KEY'), ROOT / 'packaging/catalog/index')
    (state_dir / 'log.txt').write_text(f'{today}: {n} listed\n' + ''.join(f'{line}\n' for line in log))
    summary = os.environ.get('GITHUB_STEP_SUMMARY')
    if summary:
        with open(summary, 'a') as f:
            f.write(f'### Community plugins\n\n{n} listed.\n\n' + ''.join(f'- {line}\n' for line in log))
    print(f'{n} community plugins listed')
    for line in log:
        print(f'  {line}')


if __name__ == '__main__':
    sys.exit(main())
