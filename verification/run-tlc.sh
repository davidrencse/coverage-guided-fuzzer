#!/usr/bin/env bash
# Model-check every TLA+ configuration and enforce its expected outcome.
# Usage: verification/run-tlc.sh path/to/tla2tools.jar
set -euo pipefail
jar="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
cd "$(dirname "$0")/tla"

# spec  config  expected ("pass" or the invariant TLC must report as violated)
models=(
  "CampaignStore CampaignStore.cfg pass"
  "CampaignStore CampaignStore_NewestOnly.cfg FallbackComplete"
  "CgroupReaper CgroupReaper.cfg pass"
  "CgroupReaper CgroupReaper_PidOnly.cfg ReapLeavesNoOrphans"
  "FindingLifecycle FindingLifecycle_Timeout.cfg pass"
  "FindingLifecycle FindingLifecycle_Crash.cfg pass"
)

failures=0
for entry in "${models[@]}"; do
  read -r spec cfg expected <<<"$entry"
  log="$(mktemp)"
  set +e
  java -XX:+UseParallelGC -cp "$jar" tlc2.TLC -workers auto -deadlock -cleanup \
    -metadir "$(mktemp -d)" -config "$cfg" "$spec.tla" >"$log" 2>&1
  code=$?
  set -e
  if [[ "$expected" == pass ]]; then
    if [[ $code -eq 0 ]] && grep -q "No error has been found" "$log"; then
      echo "PASS  $cfg: $(grep -E 'distinct states found' "$log" | tail -1)"
    else
      echo "FAIL  $cfg: expected no violation (exit $code)"; cat "$log"; failures=$((failures + 1))
    fi
  else
    if [[ $code -ne 0 ]] && grep -q "Invariant $expected is violated" "$log"; then
      echo "PASS  $cfg: counterexample found for $expected, as intended"
    else
      echo "FAIL  $cfg: expected a $expected violation (exit $code)"; cat "$log"; failures=$((failures + 1))
    fi
  fi
  rm -f "$log"
done
exit $failures
