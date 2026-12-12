# Releasing

A release comes from the version number. Change it, push to `main`, and
`.github/workflows/release.yml` checks it, builds it, tags it and publishes it.

## Making a release

1. Set `version` under `[workspace.package]` in `Cargo.toml`, such as `0.5.0`. Every crate
   inherits it, as do `runewatt-server --version` and the version the API reports.
2. Run `cargo check` so `Cargo.lock` picks up the new version. Also run
   `cargo metadata --manifest-path fuzz/Cargo.toml --format-version 1` to refresh the fuzz
   workspace's path dependency versions. Run the same metadata command with
   `--manifest-path plugins/Cargo.toml` for the plugins' shared path dependencies. Commit all
   three lockfiles with `Cargo.toml`: release builds use `--locked` and stop on stale lockfiles.
   Refresh the bundled About inventory with `python scripts/licenses.py` (after `npm ci`
   in `web`) and commit `web/src/generated/licenses.json`; CI checks its manifest and
   lockfile fingerprints, including version-only changes.
3. Optional: write the release notes in `CHANGELOG.md` under a heading for the version, such as
   `## v0.5.0 (2026-12-01)`. Without one, the notes list the pull requests merged since the last
   release.
4. Push to `main`, directly or by merging a pull request.

The Docker build also builds and signs the packages in `plugins/release-plugins.json`.
Both the image and native archives include that offline catalog. The release smoke checks
discover its complete contents and install a theme through the real plugin API, including
automatic catalog discovery beside the native executable. Keep development and security
fixtures out of the release list. Signing secrets stay in a temporary builder directory;
only packages, the catalog, and the scoped public key are shipped.

The workflow then:

1. checks that the push changed the version, that `v0.5.0` isn't released yet, and that it
   isn't a `-dev` version;
2. tags the commit `v0.5.0`;
3. runs CI (`ci.yml`): formatting, clippy, the Rust tests and the web checks;
4. builds the image for amd64 and arm64, starts it and checks it, and pushes
   `ghcr.io/runewatt/runewatt:0.5.0`, `:0.5` and `:latest` (`docker.yml`);
5. builds `runewatt-0.5.0-linux-amd64.tar.gz` and `-arm64.tar.gz` (the server and the web UI)
   with a `SHA256SUMS` file;
6. publishes the GitHub release on the tag, with the archives.

If any step after the tag fails, nothing is released, though the image may already have been
pushed. If the failure was a fluke, **Re-run** the run. Otherwise fix the cause and release a
new version: the tag stays on the commit that failed.

## Releasing several versions in a row

Releases run one at a time, but GitHub keeps only **one waiting run** per concurrency group. If
you push a second version while the first is still waiting, the first one's run is canceled
and that version is never released. Before you push the next version, wait until the current
release run has *started*, not waiting.

**Re-running a failed run publishes it.** The tag is made at the start of the run, seconds
after the push, and the release is published on it at the end. (The workflow token can't create
a tag on a commit whose `.github/workflows` differ from `main`'s: GitHub counts that as changing
workflows and answers `HTTP 403: Resource not accessible by integration`. Tagging at the end
failed whenever a workflow changed on `main` during the build.) So a version whose run failed
after tagging only needs **Re-run**.

A version whose run was canceled before it tagged can't be tagged by the workflow once `main`'s
workflows have moved on. Publish it by hand:
1. Use **Re-run** on that run. It rebuilds the same commit and pushes its image, then fails to
   tag.
2. Publish the release from the run's `dist` artifact (`--target` takes the full commit hash):
   ```sh
   gh run download <run-id> -n dist -D dist && (cd dist && sha256sum -c SHA256SUMS)
   gh release create v0.5.0 dist/* --target "$(git rev-parse <commit>)" --title "Runewatt 0.5.0" --notes-file notes.md --latest=false
   ```
   Take the notes from the version's `CHANGELOG.md` section, plus the Install section the
   workflow adds.

Do older versions first, and keep `--latest=false`, so the newest release stays latest.

## Kinds of version

| Version | What happens |
|---|---|
| `0.5.0` | A release. The image gets `:0.5.0`, `:0.5` and `:latest` |
| `0.5.0-rc.1`, `0.5.0-beta.2` | A pre-release. The image gets `:0.5.0-rc.1` only, and the GitHub release is marked pre-release |
| `0.5.0-dev` | Never released. Use it on `main` between releases, so that builds say which release is coming |

Between releases, every push to `main` publishes `:edge` and `:sha-<commit>` images
(`docker.yml`). They aren't releases.

## After a release

Runewatt ships each change as its own patch release, so the version usually stays at the last
release until the next change bumps it. If `main` will carry unreleased work for a while, set
the next `-dev` version, such as `0.6.0-dev`, so builds say which release is coming.
