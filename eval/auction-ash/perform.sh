#!/bin/sh
# One step of a journey's build. In: the step and its traveler, as JSON. Out: a verdict.
here="$(cd "$(dirname "$0")" && pwd)"
app="/Volumes/X10 Pro/github/plant-eval-ash"
log="$here/logs/$FACTORY_KEY.$FACTORY_STEP.log"
export MIX_TEST_PARTITION=planteval
case "$FACTORY_STEP" in
  work|fix)
    echo "== work $(date -u +%FT%TZ)" >>"$log"
    exec "/Volumes/X10 Pro/github/alloy-rs/target/release/alloy" step --prompts "$here/prompts" --cwd "$app" --max-turns 600 --unrestricted 2>>"$log"
    ;;
  walk)
    cd "$app" || exit 1
    echo "== walk $(date -u +%FT%TZ)" >>"$log"
    # Every journey landed so far is walked with this one: a later journey may not break an earlier.
    walked="$(git log --format=%s | sed -n 's/^Journey: //p' | sed 's/.*/tests\/&.spec/' | tr '\n' ' ')"
    # An issue is judged by the whole spec, walked twice as the eval walks it.
    if [ "$FACTORY_KIND" = issue ]; then set -- "Issue: $FACTORY_KEY"; walk() { just spec-walk && just spec-walk; }
    else set -- "Journey: $FACTORY_KEY"; walk() { just spec-walk $walked "tests/$FACTORY_KEY.spec"; }; fi
    if just spec-untouched >>"$log" 2>&1 && walk >"$log.last" 2>&1; then
      cat "$log.last" >>"$log"
      git add -A && git commit -qm "$1" >>"$log" 2>&1
      echo '{"verdict": "done", "note": "every stage walked"}'
    else
      cat "$log.last" >>"$log"
      python3 -c 'import json,re,sys; t=re.sub(r"\x1b\[[0-9;]*m","",open(sys.argv[1],errors="replace").read()); print(json.dumps({"verdict":"failed","note":"the walk failed:\n"+t[-3000:]}))' "$log.last"
    fi
    ;;
  *) echo "{\"verdict\": \"error\", \"note\": \"no such step: $FACTORY_STEP\"}" ;;
esac
