# Releasing

A release comes from the version number. Change it, push to `main`, and
`.github/workflows/release.yml` checks it, builds it, tags it and publishes it.

## Making a release

1. Set `version` under `[workspace.package]` in `Cargo.toml`, such as `0.5.0`. Every crate
   inherits it, as do `runewatt-server --version` and the version the API reports.
2. Run `cargo check` (or let your editor do it) so `Cargo.lock` picks up the new version, and
   commit both files. The release builds with `--locked` and stops if `Cargo.lock` is stale.
3. Optional: write the release notes in `CHANGELOG.md` under a heading for the version, such as
   `## v0.5.0 (2026-12-01)`. Without one, the notes list the pull requests merged since the last
   release.
4. Push to `main`, directly or by merging a pull request.

The workflow then:

1. checks that the push changed the version, that no `v0.5.0` tag exists, and that it isn't a
   `-dev` version;
2. runs CI (`ci.yml`): formatting, clippy, the Rust tests and the web checks;
3. builds the image for amd64 and arm64, starts it and checks it, and pushes
   `ghcr.io/runewatt/runewatt:0.5.0`, `:0.5` and `:latest` (`docker.yml`);
4. builds `runewatt-0.5.0-linux-amd64.tar.gz` and `-arm64.tar.gz` (the server and the web UI)
   with a `SHA256SUMS` file;
5. tags the commit `v0.5.0` and publishes the GitHub release with the archives.

If any step fails, nothing is tagged or released. The image may already have been pushed by
then. Fix the cause, and either push again or run **Release** from the Actions tab, which
releases the version on `main` if it has no tag yet.

## Releasing several versions in a row

Releases run one at a time, but GitHub keeps only **one waiting run** per concurrency group. If
you push a second version while the first is still waiting, the first one's run is cancelled
and that version is never released. Before you push the next version, wait until the current
release run has *started*, not waiting.

**A re-run can't publish.** In a re-run (attempt 2 or later), creating the GitHub release fails
with `HTTP 403: Resource not accessible by integration`, even though CI and the image succeed.
To release a version whose run was cancelled or failed after `main` moved on:
1. Use **Re-run** on that run. It rebuilds the same commit and pushes its image.
2. Publish the release by hand from the run's `dist` artifact:
   ```sh
   gh run download <run-id> -n dist -D dist && (cd dist && sha256sum -c SHA256SUMS)
   gh release create v0.5.0 dist/* --target <commit> --title "Runewatt 0.5.0"      --notes-file notes.md --latest=false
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

Set the version to the next `-dev` version, such as `0.6.0-dev`.
