#!/bin/sh
# Does one step of a blog post. Prints a verdict; printing {} means it waits on a person.
# The step and the traveler arrive as JSON on standard input.
input=$(cat)
post="posts/$FACTORY_KEY.md"
# What the editor said when they last sent it back, if they did. Needs jq; without it the note is left out.
note=$(printf '%s' "$input" | jq -r '[.traveler.evidence[]? | select(.verdict == "rejected") | .note // ""] | last // ""' 2>/dev/null)
case "$FACTORY_STEP" in
  draft)
    mkdir -p posts
    # Swap in any agent here.
    claude -p "Write a short blog post in Markdown about $FACTORY_KEY, under 150 words. ${note:+The editor sent the last draft back with this note: $note. }Reply with the post and nothing else." >"$post" </dev/null \
      && echo "{\"verdict\": \"done\", \"evidence\": [{\"name\": \"post\", \"verdict\": \"done\", \"pointer\": \"$post\"}]}" ;;
  lint)
    words=$(wc -w <"$post" | tr -d ' ')
    if [ "$words" -le 200 ]; then
      echo '{"verdict": "done"}'
    else
      echo "{\"verdict\": \"failed\", \"note\": \"$words words, over 200\"}"
    fi ;;
  *) echo '{}' ;;
esac
