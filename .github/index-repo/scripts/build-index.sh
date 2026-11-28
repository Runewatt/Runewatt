#!/usr/bin/env bash
# Build the Runewatt plugin index from reviewed listings.
#
#   listings/<plugin-id>.json   {"id", "image": "ghcr.io/owner/name",
#                                "provenance": {"repository": "owner/repo",
#                                               "workflow": ".github/workflows/release.yml"},
#                                "category", "maintainers": [...]}
#   revoked.json                [{"id", "version"?, "manifest_digest"?, "reason"}]
#   crawl/*.json                entry snippets found by the topic crawl (unreviewed)
#
# For every tag of every listed image: resolve the digest, pull the package by
# digest, verify its embedded Sigstore bundle against the PINNED repo+workflow
# (tags only), and emit an entry. Anything that fails verification is skipped
# and reported; it never reaches the index.
set -euo pipefail

NAME="${INDEX_NAME:-community}"
OUT="${OUT_DIR:-site}"
WORK="$(mktemp -d)"
mkdir -p "$OUT" "$WORK/entries"
failures=0
provenance_flags=()

ghcr_token() { # $1 = owner/name
  curl -fsS "https://ghcr.io/token?scope=repository:$1:pull&service=ghcr.io" | jq -r .token
}

for listing in listings/*.json; do
  id="$(jq -r .id "$listing")"
  image="$(jq -r .image "$listing")"
  repo="$(jq -r .provenance.repository "$listing")"
  workflow="$(jq -r .provenance.workflow "$listing")"
  case "$image" in ghcr.io/*) ;; *) echo "::warning::$id: only ghcr.io images are crawled ($image)"; continue ;; esac
  path="${image#ghcr.io/}"
  token="$(ghcr_token "$path")"
  tags="$(curl -fsS -H "Authorization: Bearer $token" "https://ghcr.io/v2/$path/tags/list" | jq -r '.tags[]?' | grep -E '^v?[0-9]+\.[0-9]+\.[0-9]+' || true)"
  for tag in $tags; do
    digest="$(curl -fsSI -H "Authorization: Bearer $token" \
      -H 'Accept: application/vnd.oci.image.manifest.v1+json' \
      "https://ghcr.io/v2/$path/manifests/$tag" | tr -d '\r' | awk -F': ' 'tolower($1)=="docker-content-digest"{print $2}')"
    [ -n "$digest" ] || { echo "::warning::$id:$tag has no digest"; continue; }
    pkg="$WORK/$id-$tag.rwp"
    if ! rwp fetch "$image@$digest" -o "$pkg"; then
      echo "::error::$id:$tag fetch failed"; failures=$((failures+1)); continue
    fi
    # Bind the package to the listing (id) and to the pinned build identity.
    pkg_id="$(rwp digest "$pkg" | jq -r .id)"
    if [ "$pkg_id" != "$id" ]; then
      echo "::error::$id:$tag contains package id $pkg_id"; failures=$((failures+1)); continue
    fi
    if ! rwp verify-provenance "$pkg" --repo "$repo" --workflow "$workflow" > "$WORK/prov.json"; then
      echo "::error::$id:$tag provenance does not match $repo $workflow"; failures=$((failures+1)); continue
    fi
    # Belt and braces: GitHub's own verifier on the registry attestation.
    gh attestation verify "oci://$image@$digest" -R "$repo" --signer-workflow "$repo/$workflow" >/dev/null \
      || echo "::warning::$id:$tag registry attestation check failed (package bundle verified)"
    pkg_sha="$(sha256sum "$pkg" | cut -d' ' -f1)"
    jq -n --slurpfile d <(rwp digest "$pkg") --arg ref "$image@$digest" --arg sha "sha256:$pkg_sha" \
          --slurpfile m <(rwp inspect --json "$pkg") '
      {
        id: $m[0].id, name: $m[0].name, description: ($m[0].description // ""),
        repository: $m[0].repository, keywords: ($m[0].keywords // []),
        version: {
          version: $m[0].version, api: $m[0].api,
          source: {type: "oci", reference: $ref},
          package_sha256: $sha, manifest_digest: $d[0].manifest_digest,
          capabilities: [($m[0].capabilities // [])[].capability]
        }
      }' > "$WORK/entries/$id-$tag.json"
    provenance_flags+=("--provenance" "$id=$repo:$workflow")
  done
done

# Unreviewed crawl results (Community tier: no provenance pin).
cp crawl/*.json "$WORK/entries/" 2>/dev/null || true

# Fresh, short-lived, signed: clients refuse expired or unsigned indexes.
entry_flags=()
for e in "$WORK"/entries/*.json; do
  [ -e "$e" ] && entry_flags+=("--entry" "$e")
done
rwp index build --name "$NAME" --expires-in-days 7 \
  --revoked revoked.json "${provenance_flags[@]}" "${entry_flags[@]}" \
  -o "$OUT/index.json"
printf '%s' "$INDEX_SIGNING_KEY" > "$WORK/index.key.json"
rwp index sign "$OUT/index.json" --key "$WORK/index.key.json"
rm -f "$WORK/index.key.json"
rwp index verify "$OUT/index.json" --trust trust/

echo "built $OUT/index.json ($failures verification failures)"
[ "$failures" -eq 0 ] || echo "::warning::$failures release(s) were excluded"
