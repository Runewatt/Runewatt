# Sigstore test vectors

Real, publicly logged GitHub Actions attestation used to test `runewatt_pkg::provenance`
against Sigstore's production trusted root, fully offline.

- `signed-package-2.1.0-hb0f4dca_0.conda`: the attested artifact (sha256
  `54303491a8418fbed24344b513546182c29b43bf282ceb433af65e2299f9271f`).
- `conda-attestation.sigstore.json`: Sigstore bundle v0.3 (DSSE / in-toto) issued to
  `https://github.com/prefix-dev/sigstore-example/.github/workflows/action.yaml@refs/heads/main`
  by `https://token.actions.githubusercontent.com`, with a Rekor inclusion proof.

Both files are copied unmodified from the `sigstore-verify` 0.17.0 crate's test data
(https://github.com/sigstore/sigstore-rust, Apache-2.0), which took them from
https://github.com/prefix-dev/sigstore-example.
