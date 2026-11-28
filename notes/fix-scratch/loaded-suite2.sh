#!/bin/bash
cd /home/claude/runewatt
export CARGO_INCREMENTAL=0
LOG=/home/claude/fix-scratch/loaded-suite2.log
: > "$LOG"
# A pure CPU burner from the start (no cargo locks involved) ...
( while true; do timeout 60 sh -c 'while :; do :; done'; done ) &
BURN=$!
# ... plus the release build, started first so it holds no lock the tests need later.
( cargo build -p runewatt-plugin-host --release -j1 > /home/claude/fix-scratch/release-build2.log 2>&1; echo "release build done $(date +%T)" >> "$LOG" ) &
BUILD=$!
sleep 20
for run in 1 2 3; do
  echo "=== run $run start $(date +%T) load=$(cut -d' ' -f1-3 /proc/loadavg) rustc-procs=$(pgrep -c rustc)" >> "$LOG"
  cargo test --workspace -j2 --no-fail-fast > /home/claude/fix-scratch/run2-$run.log 2>&1
  rc=$?
  passed=$(grep -E '^test result' /home/claude/fix-scratch/run2-$run.log | awk '{s+=$4} END {print s}')
  failed=$(grep -E '^test result' /home/claude/fix-scratch/run2-$run.log | awk '{s+=$6} END {print s}')
  echo "=== run $run end $(date +%T) rc=$rc passed=$passed failed=$failed load=$(cut -d' ' -f1-3 /proc/loadavg) rustc-procs=$(pgrep -c rustc)" >> "$LOG"
  grep -E "FAILED|panicked" /home/claude/fix-scratch/run2-$run.log | head -20 >> "$LOG"
done
kill $BURN; pkill -f "while :; do :; done"; kill $BUILD 2>/dev/null; pkill -f "cargo build -p runewatt-plugin-host --release" 2>/dev/null
echo DONE >> "$LOG"
