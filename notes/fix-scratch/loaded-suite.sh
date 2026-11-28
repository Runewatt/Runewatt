#!/bin/bash
# Run the full workspace suite 3x while a release build (then a CPU burner) loads the machine.
cd /home/claude/runewatt
export CARGO_INCREMENTAL=0
LOG=/home/claude/fix-scratch/loaded-suite.log
: > "$LOG"
( cargo build -p runewatt-plugin-host --release -j1 > /home/claude/fix-scratch/release-build.log 2>&1
  echo "release build finished at $(date +%T); switching to a 1-core CPU burner" >> "$LOG"
  while true; do timeout 60 sh -c 'while :; do :; done'; done ) &
LOADER=$!
for run in 1 2 3; do
  echo "=== run $run start $(date +%T) load=$(cut -d' ' -f1-3 /proc/loadavg)" >> "$LOG"
  cargo test --workspace -j2 --no-fail-fast > /home/claude/fix-scratch/run$run.log 2>&1
  rc=$?
  passed=$(grep -E '^test result' /home/claude/fix-scratch/run$run.log | awk '{s+=$4} END {print s}')
  failed=$(grep -E '^test result' /home/claude/fix-scratch/run$run.log | awk '{s+=$6} END {print s}')
  echo "=== run $run end $(date +%T) rc=$rc passed=$passed failed=$failed load=$(cut -d' ' -f1-3 /proc/loadavg)" >> "$LOG"
  grep -E "FAILED|panicked" /home/claude/fix-scratch/run$run.log | head -20 >> "$LOG"
done
pkill -P $LOADER; kill $LOADER 2>/dev/null; pkill -f "while :; do :; done" 2>/dev/null
echo DONE >> "$LOG"
