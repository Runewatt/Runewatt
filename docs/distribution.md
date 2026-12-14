# Runewatt plugin distribution

How a plugin gets from an author's repository to your home server, and why you
can trust what arrives. Three layers:

| Layer | Holds | Trusted for |
|---|---|---|
| **OCI registry** (ghcr.io) | the bytes, content-addressed | nothing (every byte is digest-checked) |
| **Signed index** (`index.json` + `.sig`) | discovery, the pinned build identity, revocations | listing, pins, revocations: never integrity |
| **Sigstore provenance** (embedded in the `.rwp`) | proof that the pinned GitHub workflow built this exact package | the *Verified build* badge |

For catalog installs, Runewatt servers download one small signed file and pull
packages by digest. They never call the GitHub API, so there are no per-user rate
limits. Only Install from GitHub (docs/plugins.md) asks GitHub's API for releases; community
catalog packages download straight from their repositories' release files.

---

## 1. Author → registry

Copy `.github/workflow-templates/runewatt-plugin-publish.yml` to
`.github/workflows/release.yml` in your plugin repo, set the path of your built
`.wasm`, and push a tag that matches the manifest version (`v1.2.0` ↔
`"version": "1.2.0"`). The composite action
(`.github/actions/publish-plugin/action.yml`) then:

1. `rwp pack` → `<id>-<version>.rwp` (deterministic zip, every file pinned by
   sha256 in the manifest; the manifest's sha256 is the **package identity**).
2. `actions/attest@v4` attests the **manifest digest** (subject
   `<id>@<version>`), giving a Sigstore bundle: a Fulcio certificate for the
   workflow's OIDC identity, a DSSE/in-toto SLSA provenance statement, and a
   Rekor transparency-log entry.
3. `rwp attach-provenance` embeds that bundle at
   `signatures/sigstore-bundle.json`. Signatures sit outside the manifest
   digest, so the identity does not change and the package now verifies
   **offline**, including air-gapped and sideloaded installs.
4. `rwp push` publishes a CNCF wasm OCI artifact to
   `ghcr.io/<owner>/<repo>:<version>`:
   - config `application/vnd.wasm.config.v0+json` (`architecture: wasm`,
     `os: wasip2`, `component.target: runewatt:plugin/plugin@<api>`);
   - layer 0 `application/wasm`: the component, so generic wasm tooling works;
   - layer 1 `application/vnd.runewatt.package.v1+zip`: the `.rwp` Runewatt installs.
   It prints the digest-pinned reference and writes an `entry.json` index snippet.
5. A second attestation over the OCI manifest digest is pushed to the registry,
   so `gh attestation verify oci://ghcr.io/<owner>/<repo>@sha256:… -R <owner>/<repo>`
   works with GitHub's own tooling.
6. The `.rwp` and `entry.json` are mirrored to the GitHub release as a fallback.

Requirements: a GitHub-hosted runner (self-hosted runners weaken provenance
and are surfaced from the certificate's `runner_environment` claim), and the
permissions in the template (`id-token`, `attestations`, `packages`).

## 2. Registry → index

### Official catalog

The official updating catalog is
`https://runewatt.github.io/Runewatt/catalog/index.json`. The Pages workflow publishes it
alongside the demo hourly, after a release workflow completes, and on manual dispatch.
`scripts/publish-catalog.py` reads the latest stable release archive, checks GitHub's asset
digest, signs its bundled packages, and adds hash-named `.rwp` assets to that release without
overwriting existing assets. It signs a seven-day index pointing to those immutable URLs.
Packages are not rebuilt by the indexer. New first-party plugin versions need a published
server release. Each one carries `stats.latest_release_at` (when that version first appeared in
a release, kept in `official-dates.json` on the `catalog-data` branch) and no other numbers.

**First-party plugins are Verified (v0.6.13).** The release build (`docker.yml`, called from
`release.yml` on `main`) attests every bundled package's manifest digest with
`actions/attest-build-provenance`: one Sigstore bundle whose subjects are the digests of each
`runewatt-plugin.json`. `publish-catalog.py` downloads it with `gh attestation download`,
checks it with `rwp verify-provenance` against `.github/workflows/docker.yml` on
`refs/heads/main`, embeds it in the package (`rwp attach-provenance`), pins that workflow in
the index (`--provenance <id>=Runewatt/Runewatt:.github/workflows/docker.yml@refs/heads/main`),
and uploads the bundle as its own hash-named asset that the version's `attestation` names. A
package without a bundle that verifies is listed as before, signed, without the pin.

The copies bundled with a release are packed before the release is attested, so they carry no
bundle, but their manifest digest is the one the online catalog lists. After each catalog
refresh the server downloads the `attestation` for each such digest and verifies it once
(`PluginSystem::vouch`); a bundled copy whose bundle verified is shown and installed as
Verified ("Built from github.com/Runewatt/Runewatt at <commit>"). Plugin cards show no badge
for the ordinary Signed case; only Verified, From GitHub, Community and Sideloaded are marked.

`PLUGIN_SIGNING_KEY` and `INDEX_SIGNING_KEY` are separate Actions secrets. Only their public
keys are committed under `packaging/catalog/`. Release installations register those trust
anchors and refresh the catalog once a day, retaining the bundled offline catalog.
Browse deduplicates plugin ids and prefers the newest compatible version; an equal version
uses its bundled copy. Updates still require the existing install/consent flow.
`packaging/catalog/revoked.json` supplies revocations. Plugin manifest versions must increase
when their contents change so older installations can discover the update.
The official index also names the latest release's server update archives (`server`: version,
then url, sha256 and size for each platform), from GitHub's digest of each asset. Servers set to
update themselves follow it only from the `runewatt-index` key ([docker.md](docker.md#updating)).

### Community catalog

Plugins other people publish are listed in a second signed index,
`https://runewatt.github.io/Runewatt/catalog/community.json` (index name `runewatt-community`),
built by the same Pages workflow once a day (04:43 UTC, or on manual dispatch with **crawl**
checked). Nobody reviews anything and nothing runs on our own machines: GitHub Search finds the
plugins, GitHub Releases holds the packages, GitHub's build attestations prove where they came
from, Actions does the checking and Pages serves the result. There is no database and no
telemetry; the only state is the `catalog-data` branch, which the workflow commits to.

To be listed, a plugin repository needs:

1. to be public, with the `runewatt-plugin` topic;
2. a latest release (not a draft or prerelease) with exactly one `.rwp` asset of at most 64 MiB,
   which is what the release workflow template publishes;
3. a GitHub build attestation embedded in that package (`rwp attach-provenance`), made on a
   GitHub-hosted runner by a workflow of **that** repository, for **that release's tag**. The
   attestation names the repository by its numeric id, which must be the id GitHub reports for
   the repository today, so a renamed or recreated repository cannot borrow an old build.

`scripts/community-index.py` does the crawl. For each repository the search returns it downloads
the release's package (only when the asset changed since the last run), checks GitHub's digest,
runs `rwp verify-provenance --repo`, and makes an index entry with `rwp index entry`. Then it
applies the id rules:

| Rule | As built |
|---|---|
| One repository per id | The first repository listed with an id holds it, by repository id, in `ids.json`. Holders are never pruned, so a rename or transfer keeps the id, and a new repository under a deleted one's name does not get it. |
| Runewatt's ids | `runewatt.*`, `dev.runewatt.*`, every id in the official catalog and every old id in the official migration table are never accepted. |
| Owner namespaces | An `io.github.<owner>.…` id is accepted only from that GitHub account (`-` and `_` match). |
| Forks | Listed only with at least one commit of their own (GitHub's compare of the fork's default branch with the parent's) and an id of their own, not the parent's. The entry says what it's a fork of. |
| Look-alikes | An id or name within one edit (two for names of ten letters or more) of an earlier plugin's, after folding case, accents, look-alike letters and punctuation, is listed with `similar_to` naming the earlier plugin. Earlier means Runewatt's own plugins first, then by the day each id was first held; the original is never the one flagged. |

`rwp index build` itself refuses to merge entries for one id from two repositories
(`Index::add_release` compares `source.repo_id`). Every entry carries `source` (repository,
repository id, `fork_of`, `archived`) and `stats` (stars, forks, downloads of the package
assets, latest release and last push times, and the day they were read), all as GitHub reports
them. The workflow signs the index with `INDEX_SIGNING_KEY` under the `index:runewatt-community`
scope (`packaging/catalog/index/runewatt-index.pub.json`) and checks the signature before
publishing.

It fails closed. A release that fails a check is left out and the reason goes to the run's log
and step summary (and `log.txt` on `catalog-data`). If an earlier release of the same repository
passed, that one stays listed. If GitHub errors or the rate limit runs out, what was checked
before stays and the rest waits for the next day. If the whole crawl step fails, the previous
`community.json` is published again until it expires seven days later.

Revocations go in `packaging/catalog/community-revoked.json`, the same format as `revoked.json`.
An id revoked without a version is dropped from the index; servers disable installed copies of
any revoked release at their next catalog refresh. A community index cannot revoke Runewatt's
own ids.

On a server, the community catalog is read next to the official one (`community_catalog_url`,
Settings › Plugins › Catalog, on by default in release builds; empty turns it off). The official
catalog always wins for its ids, and community entries for Runewatt's ids, or entries without a
source repository and a provenance pin, are ignored. A community plugin installs as a release of
its repository (the same checks as Install from GitHub, including the pin to that repository),
shows the **Built on GitHub** tier with its stats and any fork, archived or look-alike notes, and
never updates by itself.

## 3. Index → your home

```text
fetch index.json + index.json.sig   (one small file, ETag-cacheable)
  └─ verify_index: ed25519 signature by a key scoped `index:<name>`,
     generated_at not in the future, expires_at in the future
  └─ IndexCache.refresh: refuse an older generated_at (rollback); on any
     failure keep the last good copy until it expires, then "stale catalog"
  └─ Installer.apply_revocations: installed revoked releases → disabled
browse → consent sheet (from the manifest, not the index's claim)
install: fetch by digest → package_sha256 + manifest_digest + id + version
         must match the entry → signature policy → provenance (if pinned)
         → Installer.plan → user approves → Installer.commit
```

### Trust tiers

| Tier | Condition | Badge text |
|---|---|---|
| **Verified** | listed in a signed index with a provenance pin, *and* the package's Sigstore bundle verified against that pin | "Verified build from github.com/alice/thermo at 1a2b3c4 (refs/tags/v1.2.0)" |
| **Built on GitHub** (`repo`) | installed from a GitHub repository an admin typed or from the community catalog, and the package's Sigstore bundle names a workflow of that repository, from a tag (docs/plugins.md, "Install from GitHub") | "Built by github.com/alice/thermo (.github/workflows/release.yml)" |
| **Signed** | valid ed25519 signature from a key in your trust store whose scope covers the plugin id | "Signed by <key name>" |
| **Community** | listed in a signed index, no pin and no trusted signature | "Community listing (not verified)" |
| **Sideloaded** | a file or URL you supplied, or a GitHub release without an attestation | "Sideloaded (unverified)" |

`TrustTier::assess` and `TrustTier::label` compute these. UIs must not show the
manifest's `authors` or `repository` as the publisher: the packager writes those
(v0.1 review L4). Show the badge text.

### What re-consent covers

The lockfile stores a `ConsentProfile`: requested and approved capabilities,
`network.allow`, `allow_insecure_http`, `domains`, `entity_domains`, and memory
and storage limits. An update stops with `Error::NeedsConsent { diff }` if any
of these widens. That includes a wider host list under the same `network:http`
string (v0.1 review M3), switching on plain HTTP, new domains (which can mean
new event names), new entity platforms (sensitive ones such as `lock` and
`alarm_control_panel` are flagged), and larger limits. A capability the user
already declined is not asked again unless it changes.

### Automatic updates

After each catalog check (every `catalog_refresh_hours`, once a day by default, once at
start, and from **Settings › Server › Updates › Check now**), an
installed plugin updates by itself when all of these hold: a newer compatible
release is in the bundle or the network catalog; the installed copy and the new
one are both signed by one of Runewatt's own keys (this release's bundle key or
the catalog publisher key); nothing in its consent profile widens; it wasn't
installed from GitHub and isn't revoked. It keeps its grants
(`Approval::KeepExisting`), its settings and whether it's turned on, and the
audit log notes a `plugin_updated` system entry. Anything else waits for an
admin, as above. Settings › Plugins › Catalog › "Update official plugins by
themselves" (`plugin_auto_update`, on by default) turns it off.

---

## What Sigstore verification checks

`provenance::verify_bundle(subject_digest, bundle, policy)` uses
`sigstore-verify` 0.17 with Sigstore's **production trusted root embedded at
build time** (no network). It verifies:

- the Fulcio certificate chain to the trusted root, its validity window at the
  authenticated log time, its EKU, and its embedded SCT;
- the DSSE envelope signature with the certificate key, and that the in-toto
  statement's subject digest equals the digest we pass (manifest digest or
  `.rwp` sha256);
- the Rekor entry: inclusion proof against a signed checkpoint, the signed
  entry timestamp, and consistency between the log entry and the bundle;
- issuer `https://token.actions.githubusercontent.com`;
- SAN `https://github.com/<repo>/<workflow>@<ref>` for the pinned repo
  (case-insensitive) and workflow, with `ref` matching the pinned globs
  (default `refs/tags/*`);
- the certificate's `source_repository_uri` CI claim equals the pinned repo.

Tested offline against a real GitHub Actions attestation
(`tests/fixtures/sigstore/`, from `prefix-dev/sigstore-example`): the genuine
bundle verifies, while wrong repo, wrong workflow, branch-vs-tag refs, wrong
digest, a tampered DSSE signature, and a bundle without its Rekor entry are all
rejected.

**Not checked (yet):**

- **Trusted-root refresh.** The root is a snapshot. When Sigstore rotates
  Fulcio or Rekor keys, Runewatt needs a release (or TUF refresh, a crate
  feature, not enabled) to verify new bundles.
- **Repository renames.** Pins use names, not GitHub's immutable repository and
  owner IDs (available as CI claims). Pinning IDs would stop rename/re-register
  attacks.
- **Runner type.** `runner_environment` (`self-hosted`) is reported but not
  enforced.
- **Reusable workflows.** The pin is the SAN workflow. If an author calls a
  reusable workflow, the SAN is that workflow's repo, and the pin must name it.
- **No real end-to-end run.** The template has not run on GitHub; it is linted
  with actionlint (and the script with shellcheck) only.

## Threat model

| Threat | Mitigation |
|---|---|
| Registry / CDN / MITM serves different bytes | OCI pull by digest only; manifest bytes and layer bytes hashed; `package_sha256` and `manifest_digest` from the signed index |
| Malicious or compromised mirror serves an old index (hides a revocation) | `expires_at` (7 days), `generated_at` rollback check, last-good cache |
| Index entry points at a different package (disguised downgrade or swap) | Entry id, version, api and digests must match the fetched manifest (review L5) |
| Author account compromised, attacker publishes from a laptop | No Rekor-logged attestation from the pinned workflow, so it fails provenance and is never indexed |
| Attacker edits the release workflow | The SAN includes the workflow path; only the pinned file counts. Tag-only refs block branch builds. |
| Update quietly widens permissions | Full `ConsentDiff`; `commit(KeepExisting)` refuses any widening |
| Server update archive swapped | Only an index signed by the built-in `runewatt-index` key names one; its sha256 is checked before unpacking, and the server's again before each start. The new server runs as the same unprivileged user that downloaded it |
| Known-bad release already installed | Signed `revoked` list; `apply_revocations` disables it and blocks re-enabling |
| Downloaded trust key escapes the trust dir or claims `*` | `TrustStore::write_key` derives the file name from the recomputed key id and refuses wildcard scopes; `load_dir` fails closed on id mismatch (review L6) |
| SSRF via index-supplied URLs | https only; redirects only to the same host or GitHub release CDNs; non-public addresses refused by a resolver at **connect time** (no DNS-rebinding gap), using the same strict check as plugin HTTP. The server ignores `HTTP(S)_PROXY` for catalog fetches unless Settings › Plugins › Use the system proxy is on (`--plugin-catalog-use-proxy`); through a proxy only https and IP-literal checks apply |
| Revoked release reinstalled by sideload | revocations from every verified index are remembered (`plugins/revocations.json`) and refused on every install path |
| Catalog changes between review and install | the UI sends the reviewed digest (`expected_sha256`); different bytes fail with `package_changed` |
| Widening upgrade via CLI | `rwp install` refuses unless `--accept-changes` |
| Zip bombs, path traversal, oversized layers | Package limits enforced while reading; layer size checked before download; capped streaming reads |

## Failure modes

| Failure | Behavior |
|---|---|
| ghcr.io down | Index entries can use `https` sources (GitHub release mirror); offline `.rwp` + embedded bundle still installs |
| Index host down | Last good index until `expires_at`, then `IndexStale` ("stale catalog"); installed plugins keep running |
| Index key compromised | Rotate: ship a new `index:<name>` key in the trust dir; old signatures stop verifying |
| Plugin pulled from the index | Already installed copies keep working unless revoked |
| Sigstore root rotation | New bundles fail with a clear provenance error until Runewatt updates its embedded root |

---

## CLI reference (`rwp`)

```text
keygen NAME --scope GLOB...           ed25519 key (plugin-id globs or index:<name>; no implicit "*")
pack DIR -o OUT [--key K]             build a .rwp (optionally signed)
sign PKG --key K                      add an ed25519 signature
digest PKG                            JSON: id, version, manifest_digest, package_sha256, subject_name
attach-provenance PKG BUNDLE          embed a Sigstore bundle (identity unchanged)
inspect PKG [--json]                  manifest, risk tiers, entity domains, files, signatures, provenance
verify PKG [--trust DIR]              ed25519 signature policy
verify-provenance PKG|sha256:… --repo O/R --workflow PATH [--ref GLOB] [--bundle B]
push PKG REGISTRY/REPO[:TAG] [--entry-out entry.json]     publish as a wasm OCI artifact
fetch REF|URL -o OUT [--sha256 D]     download by digest and validate
install PKG|ID [--index PATH|URL --index-trust DIR] [--trust DIR] [--approve CAP|--approve-all] [--allow-downgrade]
update ID --index … --index-trust …   keep grants; stops with a consent diff; applies revocations
list | remove ID                      lockfile management
index build [PKGS] [--entry E] [--provenance id=o/r:wf[@ref]] [--revoked F] --name N [--expires-in-days D] -o OUT
index sign INDEX --key K              writes INDEX.sig
index verify INDEX --trust DIR [--dev]
search QUERY --index …
```

Network flags: `--insecure-loopback` (local registries and tests);
`--registry-user` / `--registry-password`, or `RWP_REGISTRY_USER` /
`RWP_REGISTRY_PASSWORD` (for ghcr.io: `github.actor` / `GITHUB_TOKEN`). The
legacy `rwp index PKGS --name N -o OUT` form still works.
