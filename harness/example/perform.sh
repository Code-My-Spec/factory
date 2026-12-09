#!/bin/sh
# Does a step. In: {"step": ..., "traveler": ...}. Out: a verdict, a note, and the evidence left.
case "$FACTORY_STEP" in
  test) echo '{"verdict": "done", "evidence": [{"name": "sarif", "verdict": "done", "pointer": "reports/tests.sarif"}]}' ;;
  fix)  echo '{}' ;;  # no verdict: not yet. A person has to look.
  *)    echo '{"verdict": "done", "note": "written"}' ;;
esac
