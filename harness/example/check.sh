#!/bin/sh
# Judges what a step left. In: step, traveler, evidence. Out: a verdict that overrules the step's, or nothing.
# Here the story s1 fails its tests the first time: until its traveler has a failed test on it.
if [ "$FACTORY_STEP/$FACTORY_KEY" = "test/s1" ] && ! grep -q '"verdict":"failed"'; then
  echo '{"verdict": "failed", "note": "the sarif has errors"}'
fi
