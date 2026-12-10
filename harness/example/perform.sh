#!/bin/sh
# Does a step. In: {"step": ..., "traveler": ...}. Out: a verdict, a note, and the evidence left.
case "$FACTORY_STEP" in
  measure) echo '{"verdict": "done", "evidence": [{"name": "measurements", "verdict": "done", "pointer": "reports/measurements.json"}]}' ;;
  fix)  echo '{}' ;;  # no verdict: not yet. A person has to look.
  *)    echo '{"verdict": "done", "note": "written"}' ;;
esac
