#!/usr/bin/env bash
# Coverage-guided fuzzing (cargo-fuzz / libFuzzer) of every parser that takes outside input.
#
#   ./scripts/fuzz.sh                 # seed corpora, build, run every target for $FUZZ_SECONDS (300)
#   ./scripts/fuzz.sh image ws_frames # just these targets
#   FUZZ_SECONDS=3600 FUZZ_JOBS=2 ./scripts/fuzz.sh rwp_package
#
# Needs: rustup toolchain nightly, `cargo install cargo-fuzz`, and ./plugins/build.sh run once
# (seeds come from the built example packages). Crashes land in fuzz/artifacts/<target>/;
# reproduce with `cargo +nightly fuzz run <target> fuzz/artifacts/<target>/<file>`.
# Regression inputs for fixed bugs live in fuzz/regressions/<target>/ and are replayed first.
set -euo pipefail
cd "$(dirname "$0")/.."

SECONDS_PER_TARGET="${FUZZ_SECONDS:-300}"
JOBS="${FUZZ_JOBS:-1}"
PKG_TARGETS=(rwp_package manifest config_schema dashboard_theme dashboard index sigstore_bundle image wasm_shape)
API_TARGETS=(ws_frames mcp_jsonrpc)
ALL=("${PKG_TARGETS[@]}" "${API_TARGETS[@]}")
TARGETS=("${@:-${ALL[@]}}")

C=fuzz/corpus
seed() { # seed <target> <file...>
  local t=$1; shift
  mkdir -p "$C/$t"
  for f in "$@"; do [ -f "$f" ] && cp -n "$f" "$C/$t/$(sha1sum "$f" | cut -c1-16)" 2>/dev/null || true; done
}
seed_str() { # seed_str <target> <name> <content>
  mkdir -p "$C/$1"; printf '%b' "$3" > "$C/$1/$2"
}

echo "==> seeding corpora"
shopt -s nullglob globstar
seed rwp_package plugins/dist/*.rwp
for h in plugins/dist/*.rwp; do
  unzip -p "$h" runewatt-plugin.json > "/tmp/runewatt-fuzz-manifest-$(basename "$h").json" 2>/dev/null || true
done
seed manifest /tmp/runewatt-fuzz-manifest-*.json plugins/**/pkg/runewatt-plugin.json plugins/themes/attack-fixture/cases/*/runewatt-plugin.json
mkdir -p "$C/config_schema"
for m in plugins/**/pkg/runewatt-plugin.json; do
  python3 -c 'import json,sys; m=json.load(open(sys.argv[1])); s=m.get("config_schema");
print(json.dumps({"schema": s, "config": {}}) if s else "")' "$m" > "$C/config_schema/$(echo "$m" | sha1sum | cut -c1-16)" || true
done
seed_str config_schema regex '{"schema":{"type":"object","properties":{"host":{"type":"string","pattern":"^[a-z0-9.-]+$","maxLength":64},"port":{"type":"integer","minimum":1,"maximum":65535},"mode":{"type":"string","enum":["a","b"]}},"required":["host"],"additionalProperties":false},"config":{"host":"x","port":80}}'
seed dashboard_theme crates/runewatt-pkg/tests/fixtures/dashboard-themes/**/*.json plugins/themes/*/pkg/themes/*.json plugins/themes/attack-fixture/cases/*/themes/*.json
seed dashboard plugins/themes/*/pkg/templates/*.json plugins/themes/attack-fixture/cases/*/templates/*.json
seed_str dashboard tmpl '{{ states.sensor.temperature | round(1) }} °C'
seed index plugins/dist/index.json plugins/dist/index.json.sig
seed sigstore_bundle crates/runewatt-pkg/tests/fixtures/sigstore/*.sigstore.json
mkdir -p "$C/image"
i=0
for img in plugins/themes/**/*.png plugins/themes/**/*.webp plugins/themes/**/*.jpg; do
  sz=$(stat -c %s "$img"); [ "$sz" -gt 200000 ] && continue
  case "$img" in *.png) sel='\x00';; *.webp) sel='\x01';; *) sel='\x02';; esac
  { printf "$sel"; cat "$img"; } > "$C/image/seed$i"; i=$((i+1))
done
seed wasm_shape plugins/target/wasm32-wasip2/release/*.wasm
printf '\x00asm\x0d\x00\x01\x00' > "$C/wasm_shape/empty-component"

RS=$'\x1e'
ws() { mkdir -p "$C/ws_frames"; printf '%b' "$2" > "$C/ws_frames/$1"; }
ws basic   "\x00{\"id\":1,\"type\":\"get_states\"}${RS}{\"id\":2,\"type\":\"get_config\"}${RS}{\"id\":3,\"type\":\"get_services\"}"
ws subs    "\x00{\"id\":1,\"type\":\"subscribe_entities\",\"entity_ids\":[\"light.kitchen\"]}${RS}{\"id\":2,\"type\":\"subscribe_events\",\"event_type\":\"state_changed\"}${RS}{\"id\":3,\"type\":\"unsubscribe_events\",\"subscription\":2}"
ws call    "\x02{\"id\":1,\"type\":\"call_service\",\"domain\":\"light\",\"service\":\"turn_on\",\"target\":{\"entity_id\":\"all\"},\"return_response\":false}${RS}{\"id\":2,\"type\":\"call_service\",\"domain\":\"lock\",\"service\":\"unlock\",\"target\":{\"area_id\":[\"x\"]},\"service_data\":{\"code\":\"1234\"}}"
ws batch   "\x00[{\"id\":1,\"type\":\"ping\"},{\"id\":2,\"type\":\"fire_event\",\"event_type\":\"x\",\"event_data\":{\"a\":1}}]${RS}{\"id\":3,\"type\":\"supported_features\",\"features\":{\"coalesce_messages\":1}}"
ws regs    "\x00{\"id\":1,\"type\":\"config/entity_registry/list\"}${RS}{\"id\":2,\"type\":\"config/device_registry/list\"}${RS}{\"id\":3,\"type\":\"config/area_registry/list\"}${RS}{\"id\":4,\"type\":\"config/entity_registry/list_for_display\"}"
ws tokens  "\x00{\"id\":1,\"type\":\"runewatt/tokens/scopes\"}${RS}{\"id\":2,\"type\":\"runewatt/tokens/create\",\"name\":\"t\",\"scopes\":[\"states:read:*\"],\"expires_in_days\":1}${RS}{\"id\":3,\"type\":\"runewatt/tokens/list\"}${RS}{\"id\":4,\"type\":\"runewatt/tokens/revoke\",\"token_id\":\"x\"}${RS}{\"id\":5,\"type\":\"auth/long_lived_access_token\",\"client_name\":\"c\",\"lifespan\":10}"
ws preauth "\x01{\"type\":\"auth\",\"access_token\":\"runewatt_nope\"}"
mcp() { mkdir -p "$C/mcp_jsonrpc"; printf '%b' "$2" > "$C/mcp_jsonrpc/$1"; }
mcp init  '\x00{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"f","version":"1"}}}'
mcp list  '\x00{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
mcp areas '\x01{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_api_areas","arguments":{}}}'
mcp desc  '\x00{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"describe_api","arguments":{"operation_id":"call_service"}}}'
mcp call  '\x01{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"call_api","arguments":{"operation_id":"call_service","path_params":{"domain":"light","service":"turn_on"},"body":{"entity_id":"light.kitchen"}}}}'
mcp read  '\x01{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"read_api","arguments":{"operation_id":"get_state","path_params":{"entity_id":"light.kitchen"}}}}'
mcp run   '\x01{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"run_api","arguments":{"operation_id":"call_service","path_params":{"domain":"light","service":"turn_on"},"body":{"entity_id":"light.kitchen"}}}}'
mcp find  '\x01{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"find_entities","arguments":{"query":"kit","limit":5}}}'
mcp batch '\x02[{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":7,"method":"ping"}]'

# Dictionaries: every quoted identifier the validators look for, plus JSON punctuation.
mkdir -p fuzz/dicts
{
  printf '"{"\n"}"\n"["\n"]"\n":"\n","\n"null"\n"true"\n"false"\n"\\\\u0000"\n"1e308"\n"-0"\n'
  grep -ohE '"[a-z_][a-z0-9_:./*-]{1,40}"' crates/runewatt-pkg/src/*.rs crates/runewatt-api/src/*.rs | sort -u | sed 's/^"\(.*\)"$/"\\"\1\\""/'
} > fuzz/dicts/json.dict

echo "==> building (nightly, cargo-fuzz: release + debug assertions + overflow checks)"
# Package parsers get AddressSanitizer (the image and zip codecs contain unsafe code); the API
# targets build without a sanitizer (safe Rust on tokio/axum). Separate target dirs so the two
# configurations don't rebuild each other.
# cargo-fuzz defaults --target to the triple it was itself built for, which is musl for the
# prebuilt binaries (and ASan doesn't work there): always build for this machine's host.
HOST="$(rustc +nightly -vV | sed -n 's/^host: //p')"
ASAN=(--target "$HOST" --target-dir fuzz/target-asan)
API=(--target "$HOST" --target-dir fuzz/target-api -s none --features api)
need_pkg=0; need_api=0
for t in "${TARGETS[@]}"; do case " ${API_TARGETS[*]} " in *" $t "*) need_api=1;; *) need_pkg=1;; esac; done
[ $need_pkg = 1 ] && cargo +nightly fuzz build "${ASAN[@]}"
[ $need_api = 1 ] && cargo +nightly fuzz build "${API[@]}"

mkdir -p fuzz/results
for t in "${TARGETS[@]}"; do
  opts=("${ASAN[@]}")
  case " ${API_TARGETS[*]} " in *" $t "*) opts=("${API[@]}");; esac
  if [ -d "fuzz/regressions/$t" ]; then
    echo "==> $t: replaying regressions"
    cargo +nightly fuzz run "${opts[@]}" "$t" fuzz/regressions/$t/* -- -runs=0
  fi
  maxlen=65536
  case $t in rwp_package|wasm_shape|image) maxlen=1048576;; esac
  echo "==> $t: fuzzing for ${SECONDS_PER_TARGET}s"
  cargo +nightly fuzz run "${opts[@]}" "$t" "$C/$t" -- \
    -max_total_time="$SECONDS_PER_TARGET" -jobs="$JOBS" -workers="$JOBS" -dict=fuzz/dicts/json.dict \
    -max_len=$maxlen -timeout=10 -rss_limit_mb=2048 -print_final_stats=1 \
    > "fuzz/results/$t.log" 2>&1 || echo "    !! $t stopped with a finding; see fuzz/results/$t.log and fuzz/artifacts/$t/"
  grep -E "stat::number_of_executed_units|stat::average_exec_per_sec|stat::peak_rss_mb|SUMMARY" "fuzz/results/$t.log" || true
done
echo "==> done; crashes (if any) are in fuzz/artifacts/"
