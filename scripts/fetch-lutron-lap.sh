#!/usr/bin/env bash
# Fetch Lutron's published LEAP pairing credential (the "LAP" client cert/key
# every Lutron app uses for the one-time pairing on port 8083) from
# pylutron-caseta (Apache-2.0) and place it where the lutron plugin's build
# embeds it. Not a personal secret, but not ours to redistribute either, so
# the files are git-ignored. Re-run after upgrading pylutron-caseta.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
dest="$root/plugins/lutron/assets"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
git clone -q --depth 1 https://github.com/gurumitts/pylutron-caseta.git "$tmp/src"
mkdir -p "$dest"
python3 -I - "$tmp/src/src/pylutron_caseta/assets.py" "$dest" <<'PY'
import re, sys, pathlib
text = pathlib.Path(sys.argv[1]).read_text()
out = pathlib.Path(sys.argv[2])
want = {"LAP_CERT_PEM": "lap-cert.pem", "LAP_KEY_PEM": "lap-key.pem", "LUTRON_ROOT_CA_PEM": "lutron-root-ca.pem"}
for var, name in want.items():
    m = re.search(var + r'\s*=\s*"""(.*?)"""', text, re.S)
    if not m:
        sys.exit(f"{var} not found in assets.py; pylutron-caseta changed layout")
    (out / name).write_text(m.group(1).strip() + "\n")
    print("wrote", out / name)
PY
echo "Now rebuild: plugins/build.sh"
