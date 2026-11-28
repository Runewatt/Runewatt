#!/usr/bin/env bash
# Black-box end-to-end check: build everything, install the example plugin with the real CLI,
# start the real binary, and drive it over REST like any Home Assistant client would.
#   ./scripts/e2e.sh
set -euo pipefail
cd "$(dirname "$0")/.."

PORT="${PORT:-18123}"
CFG="$(mktemp -d)"
LOG="$CFG/server.log"
BIN=target/debug/runewatt-server
trap 'kill "${PID:-0}" 2>/dev/null || true; rm -rf "$CFG"' EXIT

step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
fail() { echo "FAIL: $*"; echo "--- server log ---"; tail -40 "$LOG"; exit 1; }

step "build server + plugins"
cargo build -q -j2 -p runewatt-server
[ -f plugins/dist/virtual-thermostat.rwp ] || ./plugins/build.sh

step "trust the dev publisher key and install the thermostat plugin"
$BIN -c "$CFG" trust add plugins/dev-keys/dev.pub.json
$BIN -c "$CFG" plugin install plugins/dist/virtual-thermostat.rwp --grant-all
echo '{"name": "Study", "tick_ms": 250}' > "$CFG/plugins/config/dev.runewatt.examples.virtual_thermostat.json"

step "an unsigned package is refused by default"
UNSIGNED="$CFG/unsigned"
mkdir -p "$UNSIGNED" && cp -r plugins/virtual-thermostat/pkg/. "$UNSIGNED/"
cargo run -q -p runewatt-pkg --bin rwp -- pack "$UNSIGNED" -o "$CFG/unsigned.rwp" >/dev/null
if $BIN -c "$CFG" plugin install "$CFG/unsigned.rwp" --grant-all 2>/dev/null; then fail "unsigned package was accepted"; fi
echo "refused, as it should be"

step "start the server"
$BIN -c "$CFG" --bind "127.0.0.1:$PORT" >"$LOG" 2>&1 &
PID=$!
for _ in $(seq 50); do curl -sf "http://127.0.0.1:$PORT/api/" -o /dev/null -H "Authorization: Bearer x" 2>/dev/null && break; [ -f "$CFG/initial_token" ] && break; sleep 0.2; done
sleep 1
TOKEN="$(cat "$CFG/initial_token")"
api() { curl -sf -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' "$@"; }

step "unauthenticated requests are rejected"
code=$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/api/states")
[ "$code" = 401 ] || fail "expected 401, got $code"
echo "401"

step "plugin entities are visible over the HA REST API"
api "http://127.0.0.1:$PORT/api/states/climate.study_thermostat" | python3 -c 'import json,sys; s=json.load(sys.stdin); print(s["entity_id"], s["state"], s["attributes"]["temperature"]); assert s["state"]=="heat"' || fail "climate entity missing"

step "an entity service call is routed into the wasm plugin"
api -X POST "http://127.0.0.1:$PORT/api/services/climate/set_temperature" \
  -d '{"entity_id": "climate.study_thermostat", "temperature": 24}' \
  | python3 -c 'import json,sys; c=json.load(sys.stdin); t=[s for s in c if s["entity_id"]=="climate.study_thermostat"]; print("changed:", t[0]["attributes"]["temperature"]); assert t[0]["attributes"]["temperature"]==24' \
  || fail "set_temperature did not reach the plugin"

step "a plugin service with response data"
api -X POST "http://127.0.0.1:$PORT/api/services/virtual_thermostat/stats?return_response" -d '{}' \
  | python3 -c 'import json,sys; r=json.load(sys.stdin)["service_response"]; print(r); assert r["target"]==24' || fail "stats"

step "the sensor keeps ticking (timers run inside the sandbox)"
a=$(api "http://127.0.0.1:$PORT/api/states/sensor.study_temperature" | python3 -c 'import json,sys; print(json.load(sys.stdin)["last_updated"])')
sleep 1
b=$(api "http://127.0.0.1:$PORT/api/states/sensor.study_temperature" | python3 -c 'import json,sys; print(json.load(sys.stdin)["last_updated"])')
[ "$a" != "$b" ] || fail "sensor did not update"
echo "$a -> $b"

step "graceful shutdown persists plugin state"
kill -TERM $PID; wait $PID || true
grep -q '"target"' <(python3 -c "import json,base64; d=json.load(open('$CFG/plugins/data/dev.runewatt.examples.virtual_thermostat/kv.json')); print(base64.b64decode(d['settings']).decode())") || fail "plugin storage not persisted"
echo "plugin storage: $(python3 -c "import json,base64; d=json.load(open('$CFG/plugins/data/dev.runewatt.examples.virtual_thermostat/kv.json')); print(base64.b64decode(d['settings']).decode())")"

printf '\n\033[1;32mE2E OK\033[0m\n'
