#!/bin/sh
# Judges what a step left. In: step, traveler, evidence. Out: a verdict that overrules the step's, or nothing.
# Here the wheel s1 fails its measure the first time: until its traveler has a failed measure on it.
if [ "$FACTORY_STEP/$FACTORY_KEY" = "measure/s1" ] && ! grep -q '"verdict":"failed"'; then
  echo '{"verdict": "failed", "note": "the wheel is out of true"}'
fi
