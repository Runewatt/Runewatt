#!/usr/bin/env bash
# Reviewer PoCs for the Runewatt v0.2 gate. Build the PoC plugin first:
#   (cd ../evil2 && CARGO_TARGET_DIR=/home/claude/review2/target-wasm cargo build --release --target wasm32-wasip2 --offline)
set -u
export CARGO_TARGET_DIR=/home/claude/runewatt/target
cargo test -j2 --no-run -q 2>/dev/null
A=$(ls -t $CARGO_TARGET_DIR/debug/deps/attacks-* | grep -v '\.d$' | head -1)
B=$(ls -t $CARGO_TARGET_DIR/debug/deps/schema_bomb-* | grep -v '\.d$' | head -1)
S=$(ls -t $CARGO_TARGET_DIR/debug/deps/schema_dos-* | grep -v '\.d$' | head -1)
echo "== schema bomb (config_schema {\"allOf\":[{\"\$ref\":\"#\"}]})"
CASE=boot timeout 120 $B --nocapture --test-threads=1 boot_path 2>&1 | grep -E "PROVEN|NOT REPRO|installed"
CASE=ws timeout 120 $B --nocapture --test-threads=1 ws_install 2>&1 | grep -E "PROVEN|NOT REPRO|search"
echo; echo "== attacks"
timeout 600 $A --nocapture --test-threads=1 h2_squat m2_integration m1_cross h2_stall h2_sensitive 2>&1 | grep -vE "^\s*$|^running|^test result" 
SLOW=1 ROUNDS=16 timeout 300 $A --nocapture --test-threads=1 h1_event_flood 2>&1 | grep -E "slow all|fired|UI res"
SLOW=6 ROUNDS=16 timeout 300 $A --nocapture --test-threads=1 h1_event_flood 2>&1 | grep -E "slow all|fired"
echo; echo "== long runs (see amp-ab.txt, devspam-run.txt): LONG=1 ELEMS=0|7290 DUR=120 \$A h1_recorder ; DUR=90 \$A h1_device"
