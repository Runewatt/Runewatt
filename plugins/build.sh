#!/usr/bin/env bash
# Build, pack and sign the example and integration plugins into plugins/dist/.
#   ./build.sh            (uses/creates a local dev signing key in plugins/dev-keys/)
# gate-fixture, backup-fixture and sandbox-probe are test fixtures: the tests that use them package them themselves.
set -euo pipefail
cd "$(dirname "$0")"
ROOT="$(cd .. && pwd)"

cargo build --release --target wasm32-wasip2
( cd "$ROOT" && cargo build -q -p runewatt-pkg --bin rwp )
RWP="$ROOT/target/debug/rwp"

mkdir -p dist dev-keys
if [ ! -f dev-keys/dev.key.json ]; then
  "$RWP" keygen dev --scope 'dev.runewatt.examples.*' --out dev-keys
fi
# Keep existing local development keys useful after the official ID rename. This is a
# public trust record only. Official IDs stay exact: runewatt.* is a broad publisher scope
# and must not bypass the normal trust-import check, even in local development builds.
python3 - <<'PY'
import json
from pathlib import Path
p = Path('dev-keys/dev.pub.json')
key = json.loads(p.read_text())
official = set(json.loads(Path('id-migrations.json').read_text()).values())
release = json.loads(Path('release-plugins.json').read_text())
official.update(json.loads((Path(name) / 'pkg/runewatt-plugin.json').read_text())['id'] for name in release['integrations'])
key['scopes'] = sorted((set(key['scopes']) - {'runewatt.*'}) | {'dev.runewatt.examples.*'} | official)
p.write_text(json.dumps(key, indent=2) + '\n')
PY

PLUGINS=(
  # SDK examples and security fixtures
  virtual-thermostat malicious-test attack-fixture hello
  # Contract fixtures: previous version (0.1) and the experimental async draft
  compat-v0-1 async-hello async-lan
  # Integrations
  telegram discord slack matrix ntfy pushover gotify email open-meteo calendars caldav-todo
  adguard alexa apple-tv august awair bacnet ble-sensors bond bravia bthome consoles daikin denon-avr dropbox ecobee ecowitt elgato enphase esphome forecast-solar frigate fritzbox fronius google-cast google-drive govee heos homekit homekit-bridge hue iaqualink ipp ir jellyfin jvc-projector kasa knx kodi lg-thinq lifx lutron
  matter miele modbus moonraker mqtt musiccast nanoleaf night-sky nuki nut octoprint onedrive onvif openwrt pihole plex powerview powerwall redfish reolink rest roborock roku roomba rtsp-camera samsung-smartthings samsung-tv schlage sftp shelly sofabaton solaredge sonos spotify subsonic switchbot tasmota tesla tesla-wall-connector tuya twinkly unfolded-circle unifi unifi-protect webos wiz wled xsense yeelight zwave-js
)
THEMES=(neon-arcade linen deco bauhaus letterpress teletext memphis atomic millennium cottage swiss diner solarpunk cassette-futurism farmhouse-modern shipboard nightwire hana)

packages=()
for p in "${PLUGINS[@]}"; do
  crate="${p//-/_}"
  cp "target/wasm32-wasip2/release/${crate}.wasm" "$p/pkg/plugin.wasm"
  "$RWP" pack "$p/pkg" -o "dist/${p}.rwp" --key dev-keys/dev.key.json
  packages+=("dist/${p}.rwp")
done
# Theme packs: appearance only (no wasm), packed and signed the same way.
for t in "${THEMES[@]}"; do
  "$RWP" pack "themes/$t/pkg" -o "dist/theme-${t}.rwp" --key dev-keys/dev.key.json
  packages+=("dist/theme-${t}.rwp")
done
"$RWP" index "${packages[@]}" --name runewatt-examples -o dist/index.json
echo "packages in $(pwd)/dist"
