#!/bin/sh
# What an assembly is made of. In: {"traveler": ...}. Out: a list of kind and key.
# A real one reads the bike's parts list, e.g. cat bikes/$FACTORY_KEY.json.
case "$FACTORY_KEY" in
  j) echo '[{"kind": "wheel", "key": "s1"}]' ;;
  *) echo '[]' ;;
esac
